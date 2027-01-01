import { LanguageProvider, loadInitialLocale, PlatformProvider, type Platform, useLanguage } from "@miao/app"
import "@miao/app/index.css"
import "./desktop.css"
import { ThemeProvider } from "@miao/ui/theme/context"
import { Channel, invoke } from "@tauri-apps/api/core"
import { getCurrentWindow } from "@tauri-apps/api/window"
import { open } from "@tauri-apps/plugin-dialog"
import { isPermissionGranted, requestPermission, sendNotification } from "@tauri-apps/plugin-notification"
import { openUrl } from "@tauri-apps/plugin-opener"
import { exit, relaunch } from "@tauri-apps/plugin-process"
import { createEffect, createResource, createSignal, ErrorBoundary, onCleanup, onMount, Show } from "solid-js"
import { render } from "solid-js/web"
import { SessionSurface } from "./session-surface"
import type { DesktopAttachment } from "./attachments"
import {
  isMacPlatform,
  isWindowsPlatform,
  readCloseBehavior,
  recommendedCloseAction,
  resolveCloseDecision,
  shouldHideWindowOnClose,
  writeCloseBehavior,
  type CloseAction,
  type CloseBehavior,
} from "./close-behavior"
import { useDesktopText } from "./i18n"
import type {
  CustomProviderConfig,
  MiaoAccountStatus,
  OAuthPollResult,
  OAuthStartResult,
  ProviderBridge,
  StoredCredentialSummary,
} from "./providers-modal"
import type { DesktopAppInfo, DesktopRemoteControlStatus, DesktopUpdateCheck } from "./settings-modal"

// The shell hands the renderer one sidecar and nothing else: the loopback URL,
// the per-launch bearer token, and the active workspace directory. Every other
// capability travels over the Rust engine's own protocol.
type ServerReadyData = {
  url: string
  username?: string | null
  password?: string | null
  workspace?: string | null
}

const platform: Platform = {
  platform: "desktop",
  openExternal: (url) => void openUrl(url),
  restart: () => relaunch(),
  notify: async (title, description) => {
    if (!(await isPermissionGranted()) && (await requestPermission()) !== "granted") return
    sendNotification({ title, body: description })
  },
  openDirectoryPickerDialog: (options) =>
    open({ directory: true, multiple: options?.multiple ?? false, title: options?.title }),
}

const isTauri = "__TAURI_INTERNALS__" in window

function awaitInitialization() {
  // Outside the shell (plain `vite dev` in a browser) there is no sidecar to
  // await; hand the surface a dev URL so the UI still renders for design work.
  if (import.meta.env.DEV && !isTauri) {
    const url = import.meta.env.VITE_DEV_ENGINE_URL
    return Promise.resolve<ServerReadyData>({
      url: url ?? "http://127.0.0.1:4999",
      username: null,
      password: url ? "probe" : "dev",
      workspace: import.meta.env.VITE_DEV_WORKSPACE ?? null,
    })
  }
  return invoke<ServerReadyData>("await_initialization", { events: new Channel() })
}

function Desktop() {
  const [ready, { refetch }] = createResource(awaitInitialization)
  const [appInfo] = createResource<DesktopAppInfo>(async () => {
    if (!isTauri) {
      return { version: "dev", platform: "web", arch: "x64", config_dir: "~/.config/miao" }
    }
    return invoke<DesktopAppInfo>("get_app_info")
  })
  const [override, setOverride] = createSignal<ServerReadyData>()
  const [targetSessionId, setTargetSessionId] = createSignal<string>()
  const [reopenProviders, setReopenProviders] = createSignal(false)
  const [switching, setSwitching] = createSignal(false)
  const [switchError, setSwitchError] = createSignal<string>()
  const [closeBehavior, setCloseBehaviorState] = createSignal<CloseBehavior>(readCloseBehavior())
  const [closePromptOpen, setClosePromptOpen] = createSignal(false)
  const [rememberCloseChoice, setRememberCloseChoice] = createSignal(true)
  let allowWindowClose = false

  const updateCloseBehavior = (next: CloseBehavior) => {
    setCloseBehaviorState(next)
    writeCloseBehavior(next)
  }

  const macPlatform = () => isMacPlatform(appInfo()?.platform)
  const windowsPlatform = () => isWindowsPlatform(appInfo()?.platform)

  const hideOrMinimizeWindow = async (win: ReturnType<typeof getCurrentWindow>) => {
    if (shouldHideWindowOnClose(appInfo()?.platform)) {
      await win.hide()
      return
    }
    await win.minimize()
  }

  const quitDesktopWindow = async (win: ReturnType<typeof getCurrentWindow>) => {
    allowWindowClose = true
    try {
      await win.destroy()
      return
    } catch {
      // Fallback for WebView2 / platform edge cases where destroy() rejects.
    }
    await invoke("kill_sidecar").catch(() => {})
    await exit(0).catch(() => {
      allowWindowClose = false
    })
  }

  const runCloseAction = async (action: CloseAction, remember: boolean) => {
    if (remember) updateCloseBehavior(action)
    setClosePromptOpen(false)
    if (!isTauri) return
    const win = getCurrentWindow()
    if (action === "minimize") {
      await hideOrMinimizeWindow(win)
      return
    }
    await quitDesktopWindow(win)
  }

  onMount(() => {
    if (!isTauri) return
    const readyFrame = requestAnimationFrame(() => {
      void invoke("mark_frontend_ready").catch(() => {})
    })
    let unlisten: (() => void) | undefined
    let disposed = false
    const win = getCurrentWindow()
    void win
      .onCloseRequested(async (event) => {
        if (allowWindowClose) return
        const decision = resolveCloseDecision(closeBehavior())
        event.preventDefault()
        if (decision === "quit") {
          await quitDesktopWindow(win)
          return
        }
        if (decision === "minimize") {
          await hideOrMinimizeWindow(win)
          return
        }
        setRememberCloseChoice(true)
        setClosePromptOpen(true)
        void win.setFocus().catch(() => {})
      })
      .then((fn) => {
        if (disposed) {
          fn()
          return
        }
        unlisten = fn
      })
      .catch(() => {})
    onCleanup(() => {
      cancelAnimationFrame(readyFrame)
      disposed = true
      unlisten?.()
    })
  })

  const active = () => override() ?? ready.latest

  const failure = () => {
    const cause = switchError() ?? ready.error
    return cause instanceof Error ? cause.message : String(cause ?? "")
  }

  const switchWorkspace = async (path?: string, sessionId?: string, relink = true, keepProviders = false) => {
    if (!isTauri || switching()) return
    setSwitching(true)
    setSwitchError(undefined)
    try {
      const next = await invoke<ServerReadyData>("switch_workspace", {
        path: path ?? null,
        sessionId: sessionId ?? null,
        relink,
      })
      setReopenProviders(keepProviders)
      setTargetSessionId(sessionId)
      setOverride(next)
    } catch (cause) {
      setSwitchError(cause instanceof Error ? cause.message : String(cause))
    } finally {
      setSwitching(false)
    }
  }

  const pickWorkspace = async (sessionId?: string) => {
    if (!isTauri || switching()) return
    setSwitchError(undefined)
    try {
      const picked = await open({ directory: true, multiple: false })
      if (typeof picked === "string" && picked.trim()) {
        await switchWorkspace(picked, sessionId, true)
      }
    } catch (cause) {
      setSwitchError(cause instanceof Error ? cause.message : String(cause))
    }
  }

  const openPath = (path: string) => {
    if (!isTauri || !path) return
    void invoke("open_path", { path, appName: null }).catch(() => {})
  }

  const openConfigDir = () => {
    if (!isTauri) return
    void invoke("open_config_dir").catch(() => {})
  }

  const checkUpdate = async (): Promise<DesktopUpdateCheck> => {
    if (!isTauri) {
      return {
        current_version: "0.5.38",
        latest_version: "0.5.38",
        has_update: false,
        release_url: "https://github.com/mttydev/miao/releases/latest",
        download_url: "https://github.com/mttydev/miao/releases/latest/download/miao-desktop-windows-x64-setup.exe",
      }
    }
    return invoke<DesktopUpdateCheck>("check_desktop_update")
  }

  const installUpdate = async (downloadUrl: string) => {
    if (!isTauri) {
      window.open(downloadUrl, "_blank", "noopener,noreferrer")
      return
    }
    await invoke("install_desktop_update", { downloadUrl })
  }

  const openExternal = (url: string) => {
    if (!isTauri) {
      window.open(url, "_blank", "noopener,noreferrer")
      return
    }
    void openUrl(url)
  }

  const readFileBase64 = async (path: string): Promise<string> => {
    if (!isTauri) throw new Error("Document preview requires MiaoDesktop native shell")
    return invoke<string>("read_workspace_file_base64", { path })
  }

  const saveAttachment = async (name: string, dataBase64: string): Promise<string> => {
    if (!isTauri) throw new Error("Local file attachments require MiaoDesktop native shell")
    return invoke<string>("save_desktop_attachment", { name, dataBase64 })
  }

  const pickAttachments = async (): Promise<DesktopAttachment[]> => {
    if (!isTauri) return []
    const picked = await open({ directory: false, multiple: true })
    const paths = Array.isArray(picked) ? picked : typeof picked === "string" ? [picked] : []
    const items: DesktopAttachment[] = []
    for (const rawPath of paths) {
      const path = rawPath.trim()
      if (!path) continue
      const inspected = await invoke<{
        name: string
        mime: string
        local_path: string
        size: number
        data_base64: string | null
      }>("inspect_local_file", { path })
      items.push({
        name: inspected.name,
        mime: inspected.mime,
        size: inspected.size,
        localPath: inspected.local_path,
        ...(inspected.data_base64 ? { data: inspected.data_base64 } : {}),
      })
    }
    return items
  }

  const loadWorkspaceWidgets = async (workspace: string): Promise<string[]> => {
    if (!isTauri) return []
    return invoke<string[]>("list_workspace_widgets", { workspace })
  }

  const readWorkspaceDoc = async (
    workspace: string,
    kind: "memory" | "agents",
  ): Promise<{ exists: boolean; path: string; content: string }> => {
    if (!isTauri) {
      return { exists: false, path: kind === "memory" ? ".miao/MEMORY.md" : "AGENTS.md", content: "" }
    }
    return invoke<{ exists: boolean; path: string; content: string }>("read_workspace_doc", { workspace, kind })
  }

  const writeWorkspaceDoc = async (
    workspace: string,
    kind: "memory" | "agents",
    content: string,
  ): Promise<{ exists: boolean; path: string; content: string }> => {
    if (!isTauri) throw new Error("Workspace document editing requires MiaoDesktop native shell")
    return invoke<{ exists: boolean; path: string; content: string }>("write_workspace_doc", {
      workspace,
      kind,
      content,
    })
  }

  const getRemoteControlStatus = async (): Promise<DesktopRemoteControlStatus> => {
    if (!isTauri) {
      return {
        enabled: false,
        signed_in: false,
        hub_url: "https://hub.miao.biz",
        host_name: null,
        account_name: null,
        sidecar_available: false,
      }
    }
    return invoke<DesktopRemoteControlStatus>("get_remote_control_status")
  }

  const setRemoteControlEnabled = async (enabled: boolean): Promise<DesktopRemoteControlStatus> => {
    if (!isTauri) throw new Error("Remote Control requires MiaoDesktop native shell")
    return invoke<DesktopRemoteControlStatus>("set_remote_control_enabled", { enabled })
  }

  const makeProviderBridge = (workspace?: string | null): ProviderBridge => ({
    listStoredCredentials: async () => {
      if (!isTauri) return []
      return invoke<StoredCredentialSummary[]>("list_stored_credentials")
    },
    listCustomProviders: async () => {
      if (!isTauri) return []
      return invoke<CustomProviderConfig[]>("list_custom_providers")
    },
    saveProviderApiKey: async (input) => {
      if (!isTauri) throw new Error("Provider configuration requires MiaoDesktop native shell")
      await invoke("save_provider_api_key", {
        integration: input.integration,
        apiKey: input.apiKey,
        label: input.label ?? null,
        baseUrl: input.baseUrl ?? null,
        apiType: input.apiType ?? null,
        customModels: input.customModels ?? null,
      })
    },
    removeProviderCredential: async (integration, credentialId) => {
      if (!isTauri) return 0
      return invoke<number>("remove_provider_credential", {
        integration,
        credentialId: credentialId ?? null,
      })
    },
    startProviderOAuth: async (provider) => {
      if (!isTauri) throw new Error("OAuth login requires MiaoDesktop native shell")
      return invoke<OAuthStartResult>("start_provider_oauth", { provider })
    },
    pollProviderOAuth: async (flowId, label) => {
      if (!isTauri) {
        return { status: "error", message: "OAuth login requires MiaoDesktop native shell" }
      }
      return invoke<OAuthPollResult>("poll_provider_oauth", {
        flowId,
        label: label ?? null,
      })
    },
    cancelProviderOAuth: async (flowId) => {
      if (!isTauri) return
      await invoke("cancel_provider_oauth", { flowId })
    },
    syncMiaoAccountWallet: async () => {
      if (!isTauri) {
        return {
          connected: false,
          user_name: null,
          hub_url: "https://hub.miao.biz",
          currency: "CNY",
          used: 0,
          limit: null,
          models: [],
          topup_url: "https://miao.biz/zh/account/topup/",
          source: "none",
          newly_synced: false,
        }
      }
      return invoke<MiaoAccountStatus>("sync_miao_account_wallet")
    },
    loginMiaoAccountGithub: async () => {
      if (!isTauri) throw new Error("miao.biz account login requires MiaoDesktop native shell")
      return invoke<MiaoAccountStatus>("login_miao_account_github")
    },
    loginMiaoAccountEmail: async (email, password) => {
      if (!isTauri) throw new Error("miao.biz account login requires MiaoDesktop native shell")
      return invoke<MiaoAccountStatus>("login_miao_account_email", { email, password })
    },
    loginMiaoAccountPhone: async (phone, password) => {
      if (!isTauri) throw new Error("miao.biz account login requires MiaoDesktop native shell")
      return invoke<MiaoAccountStatus>("login_miao_account_phone", { phone, password })
    },
    logoutMiaoAccountWallet: async () => {
      if (!isTauri) return
      await invoke("logout_miao_account_wallet")
    },
    openExternalUrl: async (url) => {
      if (!isTauri) {
        window.open(url, "_blank", "noopener,noreferrer")
        return
      }
      await invoke("open_external_url", { url })
    },
    reloadEngine: async () => {
      await switchWorkspace(workspace ?? undefined, targetSessionId(), false, true)
    },
  })

  return (
    <>
      <Show
        when={active()}
      fallback={
        <Show when={!ready.error && !switchError()} fallback={<StartupError message={failure()} onRetry={() => void refetch()} />}>
          <div class="flex h-dvh items-center justify-center bg-v2-background-bg-deep text-12-regular text-v2-text-text-faint">
            <span class="size-2 animate-pulse rounded-full miao-accent-bg" />
          </div>
        </Show>
      }
    >
      {(data) => (
        <Show when={data()} keyed>
          {(current) => (
            <ErrorBoundary
              fallback={(err, reset) => (
                <StartupError
                  message={err instanceof Error ? err.message : String(err)}
                  onRetry={reset}
                />
              )}
            >
              <SessionSurface
                url={current.url}
                token={current.password ?? ""}
                workspace={current.workspace ?? undefined}
                initialSessionId={targetSessionId()}
                initialProvidersOpen={reopenProviders()}
                onConsumeInitialProvidersOpen={() => setReopenProviders(false)}
                providerBridge={makeProviderBridge(current.workspace)}
                appInfo={appInfo()}
                switchingWorkspace={switching()}
                workspaceError={switchError()}
                onClearWorkspaceError={() => setSwitchError(undefined)}
                onPickWorkspace={(sessionId) => void pickWorkspace(sessionId)}
                onSelectWorkspace={(dir, sessionId) => void switchWorkspace(dir, sessionId, true, false)}
                onActivateSessionWorkspace={(dir, sessionId) => void switchWorkspace(dir, sessionId, false, false)}
                onReloadEngine={(sessionId, keepProviders) =>
                  switchWorkspace(current.workspace ?? undefined, sessionId, false, keepProviders)
                }
                onOpenPath={openPath}
                onPickAttachments={isTauri ? pickAttachments : undefined}
                onSaveAttachment={saveAttachment}
                onReadFileBase64={readFileBase64}
                onLoadWorkspaceWidgets={loadWorkspaceWidgets}
                onReadWorkspaceDoc={readWorkspaceDoc}
                onWriteWorkspaceDoc={writeWorkspaceDoc}
                onOpenConfigDir={openConfigDir}
                onCheckUpdate={checkUpdate}
                onInstallUpdate={installUpdate}
                onOpenExternal={openExternal}
                onGetRemoteControlStatus={getRemoteControlStatus}
                onSetRemoteControlEnabled={setRemoteControlEnabled}
                onNotify={(title, body) => void platform.notify?.(title, body)}
                closeBehavior={closeBehavior()}
                onChangeCloseBehavior={updateCloseBehavior}
              />
            </ErrorBoundary>
          )}
        </Show>
      )}
    </Show>
      <CloseConfirmDialog
        open={closePromptOpen()}
        isMac={macPlatform()}
        isWindows={windowsPlatform()}
        remember={rememberCloseChoice()}
        onToggleRemember={setRememberCloseChoice}
        onChoose={(action) => void runCloseAction(action, rememberCloseChoice())}
        onCancel={() => setClosePromptOpen(false)}
      />
    </>
  )
}

function CloseConfirmDialog(props: {
  open: boolean
  isMac: boolean
  isWindows: boolean
  remember: boolean
  onToggleRemember: (next: boolean) => void
  onChoose: (action: CloseAction) => void
  onCancel: () => void
}) {
  const desktop = useDesktopText()
  const recommended = () => recommendedCloseAction(props.isMac ? "macos" : "other")

  createEffect(() => {
    if (!props.open) return
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        event.preventDefault()
        props.onCancel()
      }
    }
    window.addEventListener("keydown", onKeyDown)
    onCleanup(() => window.removeEventListener("keydown", onKeyDown))
  })

  return (
    <Show when={props.open}>
      <div
        class="miao-backdrop-enter fixed inset-0 z-50 flex items-center justify-center bg-black/45 p-4 backdrop-blur-[4px]"
        onClick={props.onCancel}
      >
        <div
          class="miao-modal-enter miao-modal-card w-[420px] max-w-[calc(100vw-2rem)] rounded-2xl border border-v2-border-border-muted bg-v2-background-bg-base p-5 shadow-2xl"
          onClick={(event) => event.stopPropagation()}
        >
          <h2 class="text-15-medium text-v2-text-text-base">{desktop.t("closeDialog.title")}</h2>
          <p class="mt-2 text-12-regular leading-relaxed text-v2-text-text-muted">
            {props.isMac
              ? desktop.t("closeDialog.descMac")
              : props.isWindows
                ? desktop.t("closeDialog.descWindows")
                : desktop.t("closeDialog.descOther")}
          </p>

          <label class="mt-4 flex cursor-pointer select-none items-center gap-2 text-12-regular text-v2-text-text-muted">
            <input
              type="checkbox"
              class="size-3.5 rounded accent-current"
              checked={props.remember}
              onChange={(event) => props.onToggleRemember(event.currentTarget.checked)}
            />
            <span>{desktop.t("closeDialog.remember")}</span>
          </label>

          <div class="mt-5 flex flex-wrap items-center justify-end gap-2">
            <button
              type="button"
              class="miao-press rounded-xl border border-v2-border-border-muted px-3 py-1.5 text-12-medium text-v2-text-text-muted hover:bg-v2-background-bg-layer-01 hover:text-v2-text-text-base"
              onClick={props.onCancel}
            >
              {desktop.t("closeDialog.cancel")}
            </button>
            <button
              type="button"
              class="miao-press rounded-xl px-3.5 py-1.5 text-12-medium"
              classList={{
                "miao-accent-bg text-white hover:opacity-90": recommended() === "quit",
                "border border-v2-border-border-muted bg-v2-background-bg-layer-01 text-v2-text-text-base hover:border-v2-border-border-strong":
                  recommended() !== "quit",
              }}
              onClick={() => props.onChoose("quit")}
            >
              {desktop.t("closeDialog.quit")}
            </button>
            <button
              type="button"
              class="miao-press inline-flex items-center gap-1.5 rounded-xl px-3.5 py-1.5 text-12-medium"
              classList={{
                "miao-accent-bg text-white hover:opacity-90": recommended() === "minimize",
                "border border-v2-border-border-muted bg-v2-background-bg-layer-01 text-v2-text-text-base hover:border-v2-border-border-strong":
                  recommended() !== "minimize",
              }}
              onClick={() => props.onChoose("minimize")}
            >
              <span>
                {props.isMac
                  ? desktop.t("closeDialog.minimizeMac")
                  : props.isWindows
                    ? desktop.t("closeDialog.minimizeWindows")
                    : desktop.t("closeDialog.minimizeOther")}
              </span>
              <Show when={recommended() === "minimize"}>
                <span class="rounded-full bg-white/20 px-1.5 py-0.5 text-[10px]">
                  {desktop.t("closeDialog.recommended")}
                </span>
              </Show>
            </button>
          </div>
        </div>
      </div>
    </Show>
  )
}

function StartupError(props: { message: string; onRetry: () => void }) {
  const language = useLanguage()
  return (
    <div class="flex h-dvh flex-col items-center justify-center gap-4 bg-v2-background-bg-deep px-8 text-center text-v2-text-text-base">
      <h1 class="text-15-medium">{language.t("desktop.surface.startup.title")}</h1>
      <p class="max-w-md break-words text-12-regular text-v2-text-text-muted">{props.message}</p>
      <button
        type="button"
        class="rounded-full miao-accent-bg px-4 py-1.5 text-12-medium text-white hover:opacity-90"
        onClick={props.onRetry}
      >
        {language.t("desktop.surface.action.retry")}
      </button>
    </div>
  )
}

void loadInitialLocale().then((locale) => {
  render(
    () => (
      <PlatformProvider value={platform}>
        <ThemeProvider>
          <LanguageProvider locale={locale}>
            <Desktop />
          </LanguageProvider>
        </ThemeProvider>
      </PlatformProvider>
    ),
    document.getElementById("root")!,
  )
})

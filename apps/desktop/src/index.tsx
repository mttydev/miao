import { LanguageProvider, loadInitialLocale, PlatformProvider, type Platform, useLanguage } from "@miao/app"
import "@miao/app/index.css"
import "./desktop.css"
import { ThemeProvider } from "@miao/ui/theme/context"
import { Channel, invoke } from "@tauri-apps/api/core"
import { open } from "@tauri-apps/plugin-dialog"
import { isPermissionGranted, requestPermission, sendNotification } from "@tauri-apps/plugin-notification"
import { openUrl } from "@tauri-apps/plugin-opener"
import { relaunch } from "@tauri-apps/plugin-process"
import { createResource, createSignal, Show } from "solid-js"
import { render } from "solid-js/web"
import { SessionSurface } from "./session-surface"
import type { DesktopAppInfo, DesktopUpdateCheck } from "./settings-modal"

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
      return { version: "0.5.38", platform: "web", arch: "x64", config_dir: "~/.config/miao" }
    }
    return invoke<DesktopAppInfo>("get_app_info")
  })
  const [override, setOverride] = createSignal<ServerReadyData>()
  const [targetSessionId, setTargetSessionId] = createSignal<string>()
  const [switching, setSwitching] = createSignal(false)
  const [switchError, setSwitchError] = createSignal<string>()

  const active = () => override() ?? ready.latest
  const failure = () => {
    const cause = switchError() ?? ready.error
    return cause instanceof Error ? cause.message : String(cause ?? "")
  }

  const switchWorkspace = async (path?: string, sessionId?: string, relink = true) => {
    if (!isTauri || switching()) return
    setSwitching(true)
    setSwitchError(undefined)
    try {
      const next = await invoke<ServerReadyData>("switch_workspace", {
        path: path ?? null,
        sessionId: sessionId ?? null,
        relink,
      })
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

  return (
    <Show
      when={active()}
      fallback={
        <Show when={!ready.error && !switchError()} fallback={<StartupError message={failure()} onRetry={() => void refetch()} />}>
          <div class="flex h-dvh items-center justify-center bg-v2-background-bg-deep text-12-regular text-v2-text-text-faint">
            <span class="size-2 animate-pulse rounded-full bg-v2-background-bg-accent" />
          </div>
        </Show>
      }
    >
      {(data) => (
        <Show when={data()} keyed>
          {(current) => (
            <SessionSurface
              url={current.url}
              token={current.password ?? ""}
              workspace={current.workspace ?? undefined}
              initialSessionId={targetSessionId()}
              appInfo={appInfo()}
              switchingWorkspace={switching()}
              workspaceError={switchError()}
              onClearWorkspaceError={() => setSwitchError(undefined)}
              onPickWorkspace={(sessionId) => void pickWorkspace(sessionId)}
              onSelectWorkspace={(dir, sessionId) => void switchWorkspace(dir, sessionId, true)}
              onActivateSessionWorkspace={(dir, sessionId) => void switchWorkspace(dir, sessionId, false)}
              onOpenPath={openPath}
              onOpenConfigDir={openConfigDir}
              onCheckUpdate={checkUpdate}
              onInstallUpdate={installUpdate}
              onOpenExternal={openExternal}
              onNotify={(title, body) => void platform.notify?.(title, body)}
            />
          )}
        </Show>
      )}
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
        class="rounded-full bg-v2-background-bg-accent px-4 py-1.5 text-12-medium text-v2-text-text-contrast"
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

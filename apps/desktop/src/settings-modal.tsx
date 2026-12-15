import type { EngineModelRow } from "@miao/app"
import { useLanguage } from "@miao/app"
import { useTheme } from "@miao/ui/theme/context"
import { For, Show, createEffect, createSignal, onCleanup } from "solid-js"
import { useDesktopText } from "./i18n"
import {
  CheckCircleIcon,
  DownloadIcon,
  ExternalLinkIcon,
  FolderIcon,
  MiaoCatIcon,
  RefreshIcon,
  XIcon,
} from "./icons"

export type DesktopAppInfo = {
  version: string
  platform: string
  arch: string
  config_dir: string
}

export type DesktopUpdateCheck = {
  current_version: string
  latest_version: string
  has_update: boolean
  release_url: string
  download_url?: string | null
  download_size?: number | null
  notes?: string | null
  published_at?: string | null
}

type SettingsTab = "general" | "models" | "updates" | "shortcuts"

export function SettingsModal(props: {
  open: boolean
  initialTab?: SettingsTab
  onClose: () => void
  workspace?: string
  mode: "build" | "plan"
  autoApprove: boolean
  models: EngineModelRow[]
  currentModelValue: string
  rowValue: (row: EngineModelRow) => string
  appInfo?: DesktopAppInfo
  onSwitchMode: (mode: "build" | "plan") => void
  onToggleAutoApprove: () => void
  onSelectModel: (value: string) => void
  onPickWorkspace: () => void
  onOpenConfigDir: () => void
  onCheckUpdate: () => Promise<DesktopUpdateCheck>
  onInstallUpdate: (downloadUrl: string) => Promise<void>
  onOpenExternal: (url: string) => void
}) {
  const desktop = useDesktopText()
  const language = useLanguage()
  const theme = useTheme()

  const [tab, setTab] = createSignal<SettingsTab>(props.initialTab ?? "general")
  const [checking, setChecking] = createSignal(false)
  const [installing, setInstalling] = createSignal(false)
  const [updateInfo, setUpdateInfo] = createSignal<DesktopUpdateCheck>()
  const [updateError, setUpdateError] = createSignal<string>()

  createEffect(() => {
    if (!props.open) return
    if (props.initialTab) setTab(props.initialTab)
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        event.preventDefault()
        props.onClose()
      }
    }
    window.addEventListener("keydown", onKeyDown)
    onCleanup(() => window.removeEventListener("keydown", onKeyDown))
  })

  const runCheckUpdate = async () => {
    if (checking()) return
    setChecking(true)
    setUpdateError(undefined)
    try {
      setUpdateInfo(await props.onCheckUpdate())
    } catch (cause) {
      setUpdateError(cause instanceof Error ? cause.message : String(cause))
    } finally {
      setChecking(false)
    }
  }

  const runInstallUpdate = async (url: string) => {
    if (installing()) return
    setInstalling(true)
    setUpdateError(undefined)
    try {
      await props.onInstallUpdate(url)
    } catch (cause) {
      setUpdateError(cause instanceof Error ? cause.message : String(cause))
      setInstalling(false)
    }
  }

  const navItems: Array<{ id: SettingsTab; label: () => string }> = [
    { id: "general", label: () => desktop.t("settings.general") },
    { id: "models", label: () => desktop.t("settings.models") },
    { id: "updates", label: () => desktop.t("settings.updates") },
    { id: "shortcuts", label: () => desktop.t("settings.shortcuts") },
  ]

  const shortcuts = () => [
    ["Ctrl+K", desktop.isZh() ? "打开命令面板" : "Command Palette"],
    ["Ctrl+,", desktop.t("settings.title")],
    ["Ctrl+N", desktop.t("sidebar.newTask")],
    ["Ctrl+B", desktop.isZh() ? "展开 / 收起左侧栏" : "Toggle Left Sidebar"],
    ["Ctrl+J", desktop.isZh() ? "展开 / 收起右侧栏（花费/步骤/Diff）" : "Toggle Right Sidebar (Spend / Steps / Diff)"],
    ["Enter", desktop.isZh() ? "发送消息" : "Send Message"],
    ["Shift+Enter", desktop.isZh() ? "换行" : "New Line"],
    ["Esc", desktop.isZh() ? "停止生成 / 关闭弹窗" : "Stop Run / Close Dialog"],
  ]

  const deduplicatedModels = () => {
    const byKey = new Map<string, EngineModelRow>()
    for (const row of props.models) {
      const key = String(row.model_key ?? row.model ?? "")
      if (!key) continue
      const existing = byKey.get(key)
      if (!existing || (!existing.route_id && row.route_id)) byKey.set(key, row)
    }
    return Array.from(byKey.values())
  }

  return (
    <Show when={props.open}>
      <div
        class="fixed inset-0 z-50 flex items-center justify-center bg-black/45 p-4 backdrop-blur-[2px]"
        onClick={props.onClose}
      >
        <div
          class="flex h-[520px] max-h-[85vh] w-[680px] max-w-full overflow-hidden rounded-2xl border border-v2-border-border-muted bg-v2-background-bg-base shadow-2xl"
          onClick={(event) => event.stopPropagation()}
        >
          {/* Left Settings Nav */}
          <nav class="flex w-[168px] shrink-0 flex-col border-r border-v2-border-border-muted/60 bg-v2-background-bg-deep p-3">
            <div class="mb-3 flex items-center gap-2 px-2 pt-1">
              <MiaoCatIcon class="size-5" />
              <span class="text-13-medium text-v2-text-text-base">{desktop.t("settings.title")}</span>
            </div>
            <div class="flex flex-col gap-0.5">
              <For each={navItems}>
                {(item) => (
                  <button
                    type="button"
                    class="rounded-lg px-2.5 py-2 text-left text-12-medium transition-colors"
                    classList={{
                      "bg-v2-background-bg-layer-02 text-v2-text-text-base": tab() === item.id,
                      "text-v2-text-text-muted hover:bg-v2-background-bg-layer-01 hover:text-v2-text-text-base": tab() !== item.id,
                    }}
                    onClick={() => {
                      setTab(item.id)
                      if (item.id === "updates" && !updateInfo() && !checking()) {
                        void runCheckUpdate()
                      }
                    }}
                  >
                    {item.label()}
                  </button>
                )}
              </For>
            </div>
            <div class="mt-auto px-2 text-[10px] font-mono text-v2-text-text-faint">
              v{props.appInfo?.version ?? "0.5.38"}
            </div>
          </nav>

          {/* Right Settings Content */}
          <div class="flex min-w-0 flex-1 flex-col">
            <div class="flex h-12 shrink-0 items-center justify-between border-b border-v2-border-border-muted/60 px-5">
              <h2 class="text-13-medium text-v2-text-text-base">
                {navItems.find((item) => item.id === tab())?.label()}
              </h2>
              <button
                type="button"
                class="inline-flex size-7 items-center justify-center rounded-md text-v2-text-text-faint transition-colors hover:bg-v2-background-bg-layer-01 hover:text-v2-text-text-base"
                onClick={props.onClose}
              >
                <XIcon class="size-4" />
              </button>
            </div>

            <div class="min-h-0 flex-1 overflow-y-auto p-5">
              {/* General */}
              <Show when={tab() === "general"}>
                <div class="flex flex-col gap-5">
                  <div class="flex items-center justify-between gap-4">
                    <span class="text-12-medium text-v2-text-text-base">{desktop.t("settings.appearance")}</span>
                    <div class="flex items-center rounded-lg border border-v2-border-border-muted bg-v2-background-bg-layer-01 p-0.5 text-11-medium">
                      {(["system", "light", "dark"] as const).map((scheme) => (
                        <button
                          type="button"
                          class="rounded-md px-2.5 py-1 transition-colors"
                          classList={{
                            "bg-v2-background-bg-base text-v2-text-text-base shadow-xs": theme.colorScheme() === scheme,
                            "text-v2-text-text-muted hover:text-v2-text-text-base": theme.colorScheme() !== scheme,
                          }}
                          onClick={() => theme.setColorScheme(scheme)}
                        >
                          {desktop.t(`theme.${scheme}`)}
                        </button>
                      ))}
                    </div>
                  </div>

                  <div class="flex items-center justify-between gap-4">
                    <span class="text-12-medium text-v2-text-text-base">{desktop.t("settings.language")}</span>
                    <div class="flex items-center rounded-lg border border-v2-border-border-muted bg-v2-background-bg-layer-01 p-0.5 text-11-medium">
                      <button
                        type="button"
                        class="rounded-md px-2.5 py-1 transition-colors"
                        classList={{
                          "bg-v2-background-bg-base text-v2-text-text-base shadow-xs": desktop.isZh(),
                          "text-v2-text-text-muted hover:text-v2-text-text-base": !desktop.isZh(),
                        }}
                        onClick={() => language.setLocale("zh")}
                      >
                        简体中文
                      </button>
                      <button
                        type="button"
                        class="rounded-md px-2.5 py-1 transition-colors"
                        classList={{
                          "bg-v2-background-bg-base text-v2-text-text-base shadow-xs": !desktop.isZh(),
                          "text-v2-text-text-muted hover:text-v2-text-text-base": desktop.isZh(),
                        }}
                        onClick={() => language.setLocale("en")}
                      >
                        English
                      </button>
                    </div>
                  </div>

                  <div class="flex items-center justify-between gap-4">
                    <span class="text-12-medium text-v2-text-text-base">{desktop.t("settings.mode")}</span>
                    <div class="flex items-center rounded-lg border border-v2-border-border-muted bg-v2-background-bg-layer-01 p-0.5 text-11-medium">
                      {(["build", "plan"] as const).map((next) => (
                        <button
                          type="button"
                          class="rounded-md px-2.5 py-1 transition-colors"
                          classList={{
                            "bg-v2-background-bg-base text-v2-text-text-base shadow-xs": props.mode === next,
                            "text-v2-text-text-muted hover:text-v2-text-text-base": props.mode !== next,
                          }}
                          onClick={() => props.onSwitchMode(next)}
                        >
                          {desktop.t(`mode.${next}`)}
                        </button>
                      ))}
                    </div>
                  </div>

                  <div class="flex items-center justify-between gap-4">
                    <span class="text-12-medium text-v2-text-text-base">{desktop.t("settings.permission")}</span>
                    <div class="flex items-center rounded-lg border border-v2-border-border-muted bg-v2-background-bg-layer-01 p-0.5 text-11-medium">
                      <button
                        type="button"
                        class="rounded-md px-2.5 py-1 transition-colors"
                        classList={{
                          "bg-v2-background-bg-base text-v2-text-text-base shadow-xs": !props.autoApprove,
                          "text-v2-text-text-muted hover:text-v2-text-text-base": props.autoApprove,
                        }}
                        onClick={() => props.autoApprove && props.onToggleAutoApprove()}
                      >
                        {desktop.t("perm.ask")}
                      </button>
                      <button
                        type="button"
                        class="rounded-md px-2.5 py-1 transition-colors"
                        classList={{
                          "bg-v2-background-bg-base text-v2-text-text-base shadow-xs": props.autoApprove,
                          "text-v2-text-text-muted hover:text-v2-text-text-base": !props.autoApprove,
                        }}
                        onClick={() => !props.autoApprove && props.onToggleAutoApprove()}
                      >
                        {desktop.t("perm.auto")}
                      </button>
                    </div>
                  </div>

                  <div class="border-t border-v2-border-border-muted/60 pt-4">
                    <div class="flex items-center justify-between gap-3">
                      <div class="min-w-0">
                        <div class="text-12-medium text-v2-text-text-base">{desktop.t("settings.workspace")}</div>
                        <div class="mt-0.5 truncate font-mono text-[11px] text-v2-text-text-faint">
                          {props.workspace ?? desktop.t("workspace.default")}
                        </div>
                      </div>
                      <button
                        type="button"
                        class="inline-flex shrink-0 items-center gap-1.5 rounded-lg border border-v2-border-border-muted px-2.5 py-1.5 text-11-medium text-v2-text-text-base hover:bg-v2-background-bg-layer-01"
                        onClick={() => {
                          props.onClose()
                          props.onPickWorkspace()
                        }}
                      >
                        <FolderIcon class="size-3.5" />
                        {desktop.t("settings.changeFolder")}
                      </button>
                    </div>

                    <div class="mt-4 flex items-center justify-between gap-3">
                      <div class="min-w-0">
                        <div class="text-12-medium text-v2-text-text-base">{desktop.t("settings.configDir")}</div>
                        <div class="mt-0.5 truncate font-mono text-[11px] text-v2-text-text-faint">
                          {props.appInfo?.config_dir ?? "~/.config/miao"}
                        </div>
                      </div>
                      <button
                        type="button"
                        class="inline-flex shrink-0 items-center gap-1.5 rounded-lg border border-v2-border-border-muted px-2.5 py-1.5 text-11-medium text-v2-text-text-base hover:bg-v2-background-bg-layer-01"
                        onClick={props.onOpenConfigDir}
                      >
                        <ExternalLinkIcon class="size-3.5" />
                        {desktop.t("settings.openConfig")}
                      </button>
                    </div>
                  </div>
                </div>
              </Show>

              {/* Models */}
              <Show when={tab() === "models"}>
                <div class="flex flex-col gap-3">
                  <p class="text-11-regular leading-relaxed text-v2-text-text-faint">
                    {desktop.t("settings.modelsHint")}
                  </p>
                  <div class="flex flex-col gap-1">
                    <For each={deduplicatedModels()}>
                      {(row) => {
                        const value = () => props.rowValue(row)
                        const active = () => value() === props.currentModelValue
                        return (
                          <button
                            type="button"
                            class="flex w-full items-center justify-between gap-3 rounded-lg border px-3 py-2 text-left transition-colors"
                            classList={{
                              "border-v2-border-border-strong bg-v2-background-bg-layer-01": active(),
                              "border-transparent hover:bg-v2-background-bg-layer-01/60": !active(),
                            }}
                            onClick={() => props.onSelectModel(value())}
                          >
                            <div class="min-w-0">
                              <div class="truncate text-12-medium text-v2-text-text-base">
                                {String(row.model_key ?? row.model ?? "")}
                              </div>
                              <Show when={row.protocol}>
                                <div class="font-mono text-[10px] text-v2-text-text-faint">{String(row.protocol)}</div>
                              </Show>
                            </div>
                            <Show when={active()}>
                              <CheckCircleIcon class="size-4 shrink-0 text-v2-state-fg-success" />
                            </Show>
                          </button>
                        )
                      }}
                    </For>
                  </div>
                </div>
              </Show>

              {/* Software Updates */}
              <Show when={tab() === "updates"}>
                <div class="flex flex-col gap-4">
                  <div class="flex items-center justify-between gap-4 rounded-xl border border-v2-border-border-muted bg-v2-background-bg-layer-01/60 p-4">
                    <div class="flex items-center gap-3">
                      <MiaoCatIcon class="size-10" />
                      <div>
                        <div class="text-13-medium text-v2-text-text-base">MiaoDesktop</div>
                        <div class="mt-0.5 font-mono text-11-regular text-v2-text-text-faint">
                          {desktop.t("settings.currentVersion")} v{props.appInfo?.version ?? "0.5.38"}
                          <Show when={props.appInfo?.platform}>
                            <span> · {props.appInfo?.platform}/{props.appInfo?.arch}</span>
                          </Show>
                        </div>
                      </div>
                    </div>
                    <button
                      type="button"
                      disabled={checking()}
                      class="inline-flex items-center gap-1.5 rounded-lg border border-v2-border-border-muted bg-v2-background-bg-base px-3 py-1.5 text-11-medium text-v2-text-text-base transition-colors hover:bg-v2-background-bg-layer-02 disabled:opacity-50"
                      onClick={() => void runCheckUpdate()}
                    >
                      <RefreshIcon class={`size-3.5 ${checking() ? "animate-spin" : ""}`} />
                      {checking() ? desktop.t("settings.checking") : desktop.t("settings.checkUpdate")}
                    </button>
                  </div>

                  <Show when={updateError()}>
                    {(err) => (
                      <div class="rounded-xl border border-v2-state-border-danger bg-v2-state-bg-danger px-3.5 py-2.5 text-11-regular text-v2-state-fg-danger">
                        {err()}
                      </div>
                    )}
                  </Show>

                  <Show when={updateInfo()}>
                    {(info) => (
                      <div class="flex flex-col gap-3 rounded-xl border border-v2-border-border-muted p-4">
                        <div class="flex items-center justify-between gap-2">
                          <div class="flex items-center gap-2">
                            <CheckCircleIcon
                              class={`size-4 ${info().has_update ? "text-v2-background-bg-accent" : "text-v2-state-fg-success"}`}
                            />
                            <span class="text-12-medium text-v2-text-text-base">
                              {info().has_update
                                ? `${desktop.t("settings.updateAvailable")}: v${info().latest_version}`
                                : desktop.t("settings.upToDate")}
                            </span>
                          </div>
                          <span class="font-mono text-11-regular text-v2-text-text-faint">
                            v{info().latest_version}
                          </span>
                        </div>

                        <Show when={info().notes}>
                          {(notes) => (
                            <div class="max-h-36 overflow-y-auto rounded-lg bg-v2-background-bg-layer-01 p-2.5 font-mono text-[11px] leading-relaxed text-v2-text-text-muted whitespace-pre-wrap">
                              {notes().slice(0, 1200)}
                            </div>
                          )}
                        </Show>

                        <div class="flex flex-wrap items-center gap-2 pt-1">
                          <Show when={info().download_url}>
                            {(dlUrl) => (
                              <button
                                type="button"
                                disabled={installing()}
                                class="inline-flex items-center gap-1.5 rounded-lg bg-v2-text-text-base px-3.5 py-1.5 text-11-medium text-v2-background-bg-base transition-opacity hover:opacity-85 disabled:opacity-40"
                                onClick={() => void runInstallUpdate(dlUrl())}
                              >
                                <DownloadIcon class="size-3.5" />
                                {installing()
                                  ? desktop.t("settings.downloading")
                                  : info().has_update
                                    ? desktop.t("settings.downloadInstall")
                                    : desktop.isZh()
                                      ? "重新下载安装包"
                                      : "Reinstall Latest"}
                              </button>
                            )}
                          </Show>
                          <button
                            type="button"
                            class="inline-flex items-center gap-1.5 rounded-lg border border-v2-border-border-muted px-3 py-1.5 text-11-medium text-v2-text-text-muted hover:bg-v2-background-bg-layer-01 hover:text-v2-text-text-base"
                            onClick={() => props.onOpenExternal(info().release_url)}
                          >
                            <ExternalLinkIcon class="size-3.5" />
                            {desktop.t("settings.viewRelease")}
                          </button>
                        </div>
                      </div>
                    )}
                  </Show>
                </div>
              </Show>

              {/* Shortcuts */}
              <Show when={tab() === "shortcuts"}>
                <div class="flex flex-col divide-y divide-v2-border-border-muted/60">
                  <For each={shortcuts()}>
                    {([key, desc]) => (
                      <div class="flex items-center justify-between py-2.5 text-12-regular">
                        <span class="text-v2-text-text-muted">{desc}</span>
                        <kbd class="rounded border border-v2-border-border-muted bg-v2-background-bg-layer-01 px-2 py-0.5 font-mono text-[11px] text-v2-text-text-base">
                          {key}
                        </kbd>
                      </div>
                    )}
                  </For>
                </div>
              </Show>
            </div>
          </div>
        </div>
      </div>
    </Show>
  )
}

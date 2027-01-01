import type {
  EngineAcpAgentEntry,
  EngineAcpListResponse,
  EngineAcpProbeResult,
  EngineAcpTrustTier,
  EngineExternalSyncRunReport,
  EngineExternalSyncStatus,
  EngineModelRow,
  EngineProviderCatalogRow,
} from "@miao/app"
import { resolveHonestyMatrix, trustBadgeLabel } from "./acp-agents"
import { useLanguage } from "@miao/app"
import { useTheme } from "@miao/ui/theme/context"
import { For, Show, createEffect, createMemo, createSignal, onCleanup } from "solid-js"
import { useDesktopText } from "./i18n"
import {
  CheckCircleIcon,
  DownloadIcon,
  ExternalLinkIcon,
  FolderIcon,
  HistoryIcon,
  KeyIcon,
  MiaoCatIcon,
  RefreshIcon,
  SearchIcon,
  XIcon,
} from "./icons"
import { filterCatalogModels, filterHistoryModels } from "./model-search"
import {
  formatRelativeModelTime,
  resolveCatalogMatch,
  type StoredModelBinding,
} from "./model-store"
import { ProvidersPanel, type MiaoAccountStatus, type ProviderBridge } from "./providers-modal"
import type { CloseBehavior } from "./close-behavior"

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

export type DesktopRemoteControlStatus = {
  enabled: boolean
  signed_in: boolean
  hub_url: string
  host_name?: string | null
  account_name?: string | null
  sidecar_available: boolean
}

export type SettingsTab = "general" | "providers" | "models" | "sync" | "updates" | "shortcuts"

export function SettingsModal(props: {
  open: boolean
  initialTab?: SettingsTab
  onClose: () => void
  workspace?: string
  mode: "build" | "plan"
  autoApprove: boolean
  autoResume?: boolean
  onToggleAutoResume?: () => void
  closeBehavior?: CloseBehavior
  onChangeCloseBehavior?: (next: CloseBehavior) => void
  remoteControl?: DesktopRemoteControlStatus
  remoteControlBusy?: boolean
  onToggleRemoteControl?: () => void
  models: EngineModelRow[]
  providerCatalog: EngineProviderCatalogRow[]
  providerBridge: ProviderBridge
  onRefreshProviderCatalog?: () => Promise<void>
  onWalletChange?: (wallet: MiaoAccountStatus | undefined) => void
  modelHistory: StoredModelBinding[]
  rememberedModel?: StoredModelBinding
  currentModelValue: string
  currentModelName?: string
  rowValue: (row: EngineModelRow) => string
  appInfo?: DesktopAppInfo
  onSwitchMode: (mode: "build" | "plan") => void
  onToggleAutoApprove: () => void
  onSelectModel: (value: string, fallback?: StoredModelBinding) => void
  onRemoveModelHistory?: (entry: StoredModelBinding) => void
  onClearModelHistory?: () => void
  onPickWorkspace: () => void
  onOpenConfigDir: () => void
  onCheckUpdate: () => Promise<DesktopUpdateCheck>
  onInstallUpdate: (downloadUrl: string) => Promise<void>
  onOpenExternal: (url: string) => void
  onExternalSyncStatus?: () => Promise<EngineExternalSyncStatus>
  onExternalSyncConfigure?: (input: {
    enabled: string[]
    autoSyncOnStartup?: boolean
    syncMemories?: boolean
  }) => Promise<EngineExternalSyncStatus>
  onExternalSyncRun?: (sources?: string[]) => Promise<EngineExternalSyncRunReport>
  onAcpList?: () => Promise<EngineAcpListResponse>
  onAcpAdd?: (input: {
    name: string
    command?: string[]
    url?: string
    sha256?: string
    version?: string
    trust?: EngineAcpTrustTier
    description?: string
    auto_approve?: boolean
  }) => Promise<EngineAcpAgentEntry>
  onAcpRemove?: (name: string) => Promise<{ name: string; removed: boolean }>
  onAcpProbe?: (name: string) => Promise<EngineAcpProbeResult>
  onAcpChat?: (agentId: string) => void
}) {
  const desktop = useDesktopText()
  const language = useLanguage()
  const theme = useTheme()

  const [tab, setTab] = createSignal<SettingsTab>(props.initialTab ?? "general")
  const [modelQuery, setModelQuery] = createSignal("")
  const [checking, setChecking] = createSignal(false)
  const [installing, setInstalling] = createSignal(false)
  const [updateInfo, setUpdateInfo] = createSignal<DesktopUpdateCheck>()
  const [updateError, setUpdateError] = createSignal<string>()
  const [syncStatus, setSyncStatus] = createSignal<EngineExternalSyncStatus>()
  const [syncLoading, setSyncLoading] = createSignal(false)
  const [syncRunning, setSyncRunning] = createSignal(false)
  const [syncBanner, setSyncBanner] = createSignal<string>()
  const [syncError, setSyncError] = createSignal<string>()
  const [acpData, setAcpData] = createSignal<EngineAcpListResponse>()
  const [acpBusy, setAcpBusy] = createSignal(false)
  const [acpError, setAcpError] = createSignal<string>()
  const [acpProbes, setAcpProbes] = createSignal<Record<string, EngineAcpProbeResult>>({})

  const loadAcpList = async () => {
    if (!props.onAcpList) return
    setAcpError(undefined)
    try {
      setAcpData(await props.onAcpList())
    } catch (cause) {
      setAcpError(cause instanceof Error ? cause.message : String(cause))
    }
  }

  const addCatalogAcp = async (id: string) => {
    if (!props.onAcpAdd || acpBusy()) return
    setAcpBusy(true)
    setAcpError(undefined)
    try {
      await props.onAcpAdd({ name: id })
      await loadAcpList()
    } catch (cause) {
      setAcpError(cause instanceof Error ? cause.message : String(cause))
    } finally {
      setAcpBusy(false)
    }
  }

  const removeAcpAgent = async (name: string) => {
    if (!props.onAcpRemove || acpBusy()) return
    setAcpBusy(true)
    setAcpError(undefined)
    try {
      await props.onAcpRemove(name)
      await loadAcpList()
    } catch (cause) {
      setAcpError(cause instanceof Error ? cause.message : String(cause))
    } finally {
      setAcpBusy(false)
    }
  }

  const probeAcpAgent = async (name: string) => {
    if (!props.onAcpProbe || acpBusy()) return
    setAcpBusy(true)
    setAcpError(undefined)
    try {
      const result = await props.onAcpProbe(name)
      setAcpProbes((prev) => ({ ...prev, [name]: result }))
    } catch (cause) {
      setAcpError(cause instanceof Error ? cause.message : String(cause))
    } finally {
      setAcpBusy(false)
    }
  }

  const loadSyncStatus = async () => {
    if (!props.onExternalSyncStatus) return
    setSyncLoading(true)
    setSyncError(undefined)
    try {
      setSyncStatus(await props.onExternalSyncStatus())
    } catch (cause) {
      setSyncError(cause instanceof Error ? cause.message : String(cause))
    } finally {
      setSyncLoading(false)
    }
  }

  const runSyncSources = async (sources?: string[]) => {
    if (!props.onExternalSyncRun || syncRunning()) return
    setSyncRunning(true)
    setSyncError(undefined)
    try {
      const report = await props.onExternalSyncRun(sources)
      setSyncBanner(
        desktop.t("sync.result", {
          sessions: report.synced_sessions,
          skipped: report.skipped_sessions,
          memories: report.synced_memories,
        }),
      )
      await loadSyncStatus()
    } catch (cause) {
      setSyncError(cause instanceof Error ? cause.message : String(cause))
    } finally {
      setSyncRunning(false)
    }
  }

  const toggleSyncSource = async (id: string) => {
    const current = syncStatus()
    if (!current || !props.onExternalSyncConfigure || syncRunning()) return
    const wasEnabled = current.config.enabled.includes(id)
    const nextEnabled = wasEnabled
      ? current.config.enabled.filter((item) => item !== id)
      : [...current.config.enabled, id]
    setSyncError(undefined)
    try {
      const updated = await props.onExternalSyncConfigure({ enabled: nextEnabled })
      setSyncStatus(updated)
    } catch (cause) {
      setSyncError(cause instanceof Error ? cause.message : String(cause))
    }
  }

  const updateSyncOption = async (patch: { autoSyncOnStartup?: boolean; syncMemories?: boolean }) => {
    const current = syncStatus()
    if (!current || !props.onExternalSyncConfigure) return
    try {
      const updated = await props.onExternalSyncConfigure({
        enabled: current.config.enabled,
        ...patch,
      })
      setSyncStatus(updated)
    } catch (cause) {
      setSyncError(cause instanceof Error ? cause.message : String(cause))
    }
  }

  createEffect(() => {
    if (!props.open) return
    if (props.initialTab) setTab(props.initialTab)
    if ((props.initialTab ?? tab()) === "sync") {
      void loadSyncStatus()
      void loadAcpList()
    }
    setModelQuery("")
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
    { id: "providers", label: () => desktop.t("settings.providers") },
    { id: "models", label: () => desktop.t("settings.models") },
    { id: "sync", label: () => desktop.t("settings.sync") },
    { id: "updates", label: () => desktop.t("settings.updates") },
    { id: "shortcuts", label: () => desktop.t("settings.shortcuts") },
  ]

  const shortcuts = () => [
    ["Ctrl+K", desktop.isZh() ? "打开命令面板" : "Command Palette"],
    ["Ctrl+,", desktop.t("settings.title")],
    ["Ctrl+N", desktop.t("sidebar.newTask")],
    ["Ctrl+B", desktop.isZh() ? "展开 / 收起左侧栏" : "Toggle Left Sidebar"],
    ["Ctrl+J", desktop.isZh() ? "展开 / 收起右侧栏（用量与计费 / 步骤 / 变更）" : "Toggle Right Sidebar (Billing / Steps / Diff)"],
    ["Enter", desktop.isZh() ? "发送消息" : "Send Message"],
    ["Shift+Enter", desktop.isZh() ? "换行" : "New Line"],
    ["Esc", desktop.isZh() ? "停止生成 / 关闭弹窗" : "Stop Run / Close Dialog"],
  ]

  const deduplicatedModels = createMemo(() => filterCatalogModels(props.models, modelQuery()))

  const filteredHistory = createMemo(() => filterHistoryModels(props.modelHistory, modelQuery()))

  const isHistoryActive = (entry: StoredModelBinding) => {
    const matched = resolveCatalogMatch(entry, props.models)
    if (matched && props.rowValue(matched) === props.currentModelValue) return true
    if (props.currentModelValue && entry.value === props.currentModelValue) return true
    return Boolean(props.currentModelName && entry.model === props.currentModelName)
  }

  return (
    <Show when={props.open}>
      <div
        class="miao-backdrop-enter fixed inset-0 z-50 flex items-center justify-center bg-black/40 p-4 backdrop-blur-[4px]"
        onClick={props.onClose}
      >
        <div
          class="miao-modal-enter miao-modal-card flex h-[560px] max-h-[86vh] w-[720px] max-w-full overflow-hidden rounded-2xl border border-v2-border-border-muted bg-v2-background-bg-base"
          onClick={(event) => event.stopPropagation()}
        >
          {/* Left Settings Nav */}
          <nav class="flex w-[184px] shrink-0 flex-col border-r border-v2-border-border-muted/60 bg-v2-background-bg-deep p-3.5">
            <div class="mb-4 flex items-center gap-2.5 px-2 pt-1">
              <MiaoCatIcon class="size-5 shrink-0" />
              <div class="flex flex-col">
                <span class="text-13-medium leading-tight text-v2-text-text-base">{desktop.t("settings.title")}</span>
                <span class="miao-kicker text-[9px] text-v2-text-text-faint">MIAO DESKTOP</span>
              </div>
            </div>
            <div class="flex flex-col gap-0.5">
              <For each={navItems}>
                {(item) => {
                  const active = () => tab() === item.id
                  return (
                    <button
                      type="button"
                      class="miao-press relative flex items-center justify-between rounded-xl px-3 py-2 text-left text-12-medium"
                      classList={{
                        "bg-v2-background-bg-base text-v2-text-text-base shadow-xs": active(),
                        "text-v2-text-text-muted hover:bg-v2-background-bg-layer-01 hover:text-v2-text-text-base": !active(),
                      }}
                      onClick={() => {
                        setTab(item.id)
                        if (item.id === "sync") void loadSyncStatus()
                        if (item.id === "updates" && !updateInfo() && !checking()) {
                          void runCheckUpdate()
                        }
                      }}
                    >
                      <span>{item.label()}</span>
                      <Show when={active()}>
                        <span class="size-1.5 rounded-full miao-accent-bg" />
                      </Show>
                    </button>
                  )
                }}
              </For>
            </div>
            <div class="mt-auto border-t border-v2-border-border-muted/50 px-2 pt-3 font-mono text-[10px] text-v2-text-text-faint">
              v{props.appInfo?.version ?? "0.5.38"}
            </div>
          </nav>

          {/* Right Settings Content */}
          <div class="flex min-w-0 flex-1 flex-col">
            <div class="flex h-13 shrink-0 items-center justify-between border-b border-v2-border-border-muted/60 px-6">
              <h2 class="text-14-medium tracking-tight text-v2-text-text-base">
                {navItems.find((item) => item.id === tab())?.label()}
              </h2>
              <button
                type="button"
                class="miao-press inline-flex size-7 items-center justify-center rounded-lg text-v2-text-text-faint hover:bg-v2-background-bg-layer-01 hover:text-v2-text-text-base"
                onClick={props.onClose}
              >
                <XIcon class="size-4" />
              </button>
            </div>

            <div class="min-h-0 flex-1 overflow-y-auto px-6 py-5">
              {/* General */}
              <Show when={tab() === "general"}>
                <div class="miao-tab-enter flex flex-col gap-5">
                  <div class="flex items-center justify-between gap-4">
                    <span class="text-12-medium text-v2-text-text-base">{desktop.t("settings.appearance")}</span>
                    <div class="flex items-center rounded-xl border border-v2-border-border-muted/80 bg-v2-background-bg-layer-01 p-0.5 text-11-medium">
                      {(["system", "light", "dark"] as const).map((scheme) => (
                        <button
                          type="button"
                          class="miao-press rounded-lg px-3 py-1"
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
                    <div class="flex items-center rounded-xl border border-v2-border-border-muted/80 bg-v2-background-bg-layer-01 p-0.5 text-11-medium">
                      <button
                        type="button"
                        class="miao-press rounded-lg px-3 py-1"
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
                        class="miao-press rounded-lg px-3 py-1"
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
                    <div class="flex items-center rounded-xl border border-v2-border-border-muted/80 bg-v2-background-bg-layer-01 p-0.5 text-11-medium">
                      {(["build", "plan"] as const).map((next) => (
                        <button
                          type="button"
                          class="miao-press rounded-lg px-3 py-1"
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
                    <div class="flex items-center rounded-xl border border-v2-border-border-muted/80 bg-v2-background-bg-layer-01 p-0.5 text-11-medium">
                      <button
                        type="button"
                        class="miao-press rounded-lg px-3 py-1"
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
                        class="miao-press rounded-lg px-3 py-1"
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

                  <Show when={props.onChangeCloseBehavior}>
                    <div class="flex items-center justify-between gap-4">
                      <div class="min-w-0">
                        <div class="text-12-medium text-v2-text-text-base">{desktop.t("settings.closeBehavior")}</div>
                        <div class="mt-0.5 text-[11px] text-v2-text-text-faint">
                          {desktop.t("settings.closeBehaviorHint")}
                        </div>
                      </div>
                      <div class="flex shrink-0 items-center rounded-xl border border-v2-border-border-muted/80 bg-v2-background-bg-layer-01 p-0.5 text-11-medium">
                        {(["ask", "minimize", "quit"] as const).map((choice) => (
                          <button
                            type="button"
                            class="miao-press rounded-lg px-2.5 py-1"
                            classList={{
                              "bg-v2-background-bg-base text-v2-text-text-base shadow-xs": (props.closeBehavior ?? "ask") === choice,
                              "text-v2-text-text-muted hover:text-v2-text-text-base": (props.closeBehavior ?? "ask") !== choice,
                            }}
                            onClick={() => props.onChangeCloseBehavior?.(choice)}
                          >
                            {choice === "ask"
                              ? desktop.t("settings.closeAsk")
                              : choice === "minimize"
                                ? desktop.t("settings.closeMinimize")
                                : desktop.t("settings.closeQuit")}
                          </button>
                        ))}
                      </div>
                    </div>
                  </Show>

                  <Show when={props.onToggleRemoteControl}>
                    <div class="flex items-center justify-between gap-4">
                      <div class="min-w-0">
                        <div class="text-12-medium text-v2-text-text-base">{desktop.t("remote.settingsTitle")}</div>
                        <div class="mt-0.5 text-[11px] text-v2-text-text-faint">
                          {props.remoteControl?.enabled && props.remoteControl.host_name
                            ? `${props.remoteControl.host_name} · ${props.remoteControl.hub_url.replace(/^https?:\/\//, "")}`
                            : desktop.t("remote.settingsHint")}
                        </div>
                      </div>
                      <button
                        type="button"
                        disabled={props.remoteControlBusy}
                        class="miao-press shrink-0 inline-flex items-center gap-1.5 rounded-xl border px-3 py-1.5 text-11-medium disabled:opacity-50"
                        classList={{
                          "miao-accent-pill border-transparent": Boolean(props.remoteControl?.enabled),
                          "border-v2-border-border-muted/80 bg-v2-background-bg-layer-01 text-v2-text-text-muted hover:text-v2-text-text-base":
                            !props.remoteControl?.enabled,
                        }}
                        onClick={() => props.onToggleRemoteControl?.()}
                      >
                        <span
                          class="size-1.5 rounded-full"
                          classList={{
                            "bg-emerald-500": Boolean(props.remoteControl?.enabled),
                            "bg-v2-text-text-faint/50": !props.remoteControl?.enabled,
                          }}
                        />
                        <span>
                          {props.remoteControlBusy
                            ? desktop.t("remote.toggling")
                            : props.remoteControl?.enabled
                              ? desktop.t("remote.on")
                              : desktop.t("remote.off")}
                        </span>
                      </button>
                    </div>
                  </Show>

                  <Show when={props.onToggleAutoResume}>
                    <div class="flex items-center justify-between gap-4">
                      <div class="min-w-0">
                        <div class="text-12-medium text-v2-text-text-base">{desktop.t("settings.autoResume")}</div>
                        <div class="mt-0.5 text-[11px] text-v2-text-text-faint">
                          {desktop.t("settings.autoResumeHint")}
                        </div>
                      </div>
                      <button
                        type="button"
                        role="switch"
                        aria-checked={Boolean(props.autoResume)}
                        class="miao-press inline-flex shrink-0 items-center gap-1.5 rounded-full border px-2.5 py-1 text-11-medium transition-colors"
                        style={{
                          background: props.autoResume ? "var(--miao-accent, #d4551d)" : "transparent",
                          "border-color": props.autoResume ? "var(--miao-accent, #d4551d)" : "var(--v2-border-strong, #8886)",
                          color: props.autoResume ? "#ffffff" : "var(--v2-text-muted, inherit)",
                        }}
                        onClick={() => props.onToggleAutoResume?.()}
                      >
                        <span>{props.autoResume ? desktop.t("sync.selected") : desktop.t("sync.unselected")}</span>
                      </button>
                    </div>
                  </Show>

                  <div class="border-t border-v2-border-border-muted/60 pt-5">
                    <div class="flex items-center justify-between gap-3">
                      <div class="min-w-0">
                        <div class="text-12-medium text-v2-text-text-base">{desktop.t("settings.workspace")}</div>
                        <div class="mt-0.5 truncate font-mono text-[11px] text-v2-text-text-faint">
                          {props.workspace ?? desktop.t("workspace.default")}
                        </div>
                      </div>
                      <button
                        type="button"
                        class="miao-press inline-flex shrink-0 items-center gap-1.5 rounded-xl border border-v2-border-border-muted px-3 py-1.5 text-11-medium text-v2-text-text-base hover:bg-v2-background-bg-layer-01"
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
                        class="miao-press inline-flex shrink-0 items-center gap-1.5 rounded-xl border border-v2-border-border-muted px-3 py-1.5 text-11-medium text-v2-text-text-base hover:bg-v2-background-bg-layer-01"
                        onClick={props.onOpenConfigDir}
                      >
                        <ExternalLinkIcon class="size-3.5" />
                        {desktop.t("settings.openConfig")}
                      </button>
                    </div>
                  </div>
                </div>
              </Show>

              {/* Providers & OAuth */}
              <Show when={tab() === "providers"}>
                <ProvidersPanel
                  active={props.open && tab() === "providers"}
                  bridge={props.providerBridge}
                  providerCatalog={props.providerCatalog}
                  models={props.models}
                  currentModelValue={props.currentModelValue}
                  rowValue={props.rowValue}
                  onSelectModel={(value) => props.onSelectModel(value)}
                  onRefreshCatalog={props.onRefreshProviderCatalog}
                  onOpenConfigDir={props.onOpenConfigDir}
                  onWalletChange={props.onWalletChange}
                />
              </Show>

              {/* Models & History */}
              <Show when={tab() === "models"}>
                <div class="miao-tab-enter flex flex-col gap-4">
                  <Show when={props.rememberedModel}>
                    {(saved) => (
                      <div class="flex items-center justify-between gap-3 rounded-xl border border-v2-border-border-muted/80 bg-v2-background-bg-deep/70 px-3.5 py-2.5">
                        <div class="min-w-0">
                          <div class="miao-kicker text-v2-text-text-faint">{desktop.t("models.remembered")}</div>
                          <div class="mt-0.5 truncate font-mono text-12-medium text-v2-text-text-base">
                            {saved().label}
                          </div>
                        </div>
                        <span class="miao-accent-pill shrink-0 rounded-full px-2.5 py-0.5 text-[10px] font-medium">
                          {desktop.t("models.current")}
                        </span>
                      </div>
                    )}
                  </Show>

                  <div class="flex items-center gap-2">
                    <div class="flex min-w-0 flex-1 items-center gap-2 rounded-xl border border-v2-border-border-muted/80 bg-v2-background-bg-deep/60 px-3 py-2 focus-within:border-v2-border-border-strong">
                      <SearchIcon class="size-3.5 shrink-0 text-v2-text-text-faint" />
                      <input
                        type="text"
                        class="min-w-0 flex-1 bg-transparent text-12-regular outline-none placeholder:text-v2-text-text-faint"
                        placeholder={desktop.isZh() ? "搜索模型或服务商（支持多关键词）…" : "Search models or providers…"}
                        value={modelQuery()}
                        onInput={(event) => setModelQuery(event.currentTarget.value)}
                      />
                      <Show when={modelQuery().trim()}>
                        <button
                          type="button"
                          class="text-v2-text-text-faint hover:text-v2-text-text-base"
                          onClick={() => setModelQuery("")}
                        >
                          <XIcon class="size-3.5" />
                        </button>
                      </Show>
                    </div>
                    <button
                      type="button"
                      class="miao-press inline-flex shrink-0 items-center gap-1.5 rounded-xl border border-v2-border-border-muted px-3 py-2 text-11-medium text-v2-text-text-base hover:bg-v2-background-bg-layer-01"
                      onClick={() => setTab("providers")}
                    >
                      <KeyIcon class="size-3.5 miao-accent-text" />
                      <span>{desktop.t("providers.configureCta")}</span>
                    </button>
                  </div>

                  {/* Previously Used Models */}
                  <div class="flex flex-col gap-1.5">
                    <div class="flex items-center justify-between">
                      <div class="flex items-center gap-1.5">
                        <HistoryIcon class="size-3.5 miao-accent-text" />
                        <span class="miao-kicker text-v2-text-text-faint">
                          {desktop.t("models.historyTitle")} ({filteredHistory().length})
                        </span>
                      </div>
                      <Show when={props.modelHistory.length > 0 && props.onClearModelHistory}>
                        <button
                          type="button"
                          class="text-[10px] text-v2-text-text-faint hover:text-v2-text-text-base"
                          onClick={() => props.onClearModelHistory?.()}
                        >
                          {desktop.t("models.clearHistory")}
                        </button>
                      </Show>
                    </div>
                    <Show
                      when={filteredHistory().length > 0}
                      fallback={
                        <div class="rounded-xl border border-dashed border-v2-border-border-muted px-3 py-4 text-center text-11-regular text-v2-text-text-faint">
                          {desktop.t("models.noHistory")}
                        </div>
                      }
                    >
                      <div class="flex max-h-[168px] flex-col gap-1 overflow-y-auto">
                        <For each={filteredHistory()}>
                          {(entry) => {
                            const matched = () => resolveCatalogMatch(entry, props.models)
                            const active = () => isHistoryActive(entry)
                            return (
                              <div
                                class="group flex items-center justify-between gap-2 rounded-xl border border-v2-border-border-muted/70 px-3 py-2 transition-colors hover:bg-v2-background-bg-layer-01"
                                classList={{ "bg-v2-background-bg-layer-01/70": active() }}
                              >
                                <button
                                  type="button"
                                  class="min-w-0 flex-1 text-left"
                                  onClick={() => {
                                    const value = matched() ? props.rowValue(matched()!) : entry.value
                                    props.onSelectModel(value, entry)
                                  }}
                                >
                                  <div class="flex items-center gap-2">
                                    <span class="truncate text-12-medium text-v2-text-text-base">{entry.model}</span>
                                    <Show when={entry.provider}>
                                      <span class="shrink-0 rounded border border-v2-border-border-muted/70 bg-v2-background-bg-deep px-1.5 py-0.5 font-mono text-[10px] text-v2-text-text-muted">
                                        {entry.provider}
                                      </span>
                                    </Show>
                                  </div>
                                  <div class="mt-0.5 font-mono text-[10px] text-v2-text-text-faint">
                                    {desktop.t("models.usedCount", { count: entry.useCount })} ·{" "}
                                    {formatRelativeModelTime(entry.lastUsedAt, desktop.isZh())}
                                  </div>
                                </button>
                                <div class="flex shrink-0 items-center gap-1">
                                  <Show when={active()}>
                                    <CheckCircleIcon class="size-4 miao-accent-text" />
                                  </Show>
                                  <Show when={props.onRemoveModelHistory}>
                                    <button
                                      type="button"
                                      class="inline-flex size-6 items-center justify-center rounded-md text-v2-text-text-faint opacity-0 transition-opacity hover:bg-v2-background-bg-layer-02 hover:text-v2-text-text-base group-hover:opacity-100"
                                      onClick={() => props.onRemoveModelHistory?.(entry)}
                                    >
                                      <XIcon class="size-3" />
                                    </button>
                                  </Show>
                                </div>
                              </div>
                            )
                          }}
                        </For>
                      </div>
                    </Show>
                  </div>

                  {/* Full Available Catalog */}
                  <div class="flex flex-col gap-1.5 border-t border-v2-border-border-muted/60 pt-3">
                    <span class="miao-kicker text-v2-text-text-faint">
                      {desktop.t("models.allTitle")} ({deduplicatedModels().length})
                    </span>
                    <div class="flex max-h-[190px] flex-col gap-1 overflow-y-auto">
                      <For each={deduplicatedModels()}>
                        {(row) => {
                          const value = () => props.rowValue(row)
                          const active = () => value() === props.currentModelValue
                          return (
                            <button
                              type="button"
                              class="miao-press flex w-full items-center justify-between gap-3 rounded-xl border border-v2-border-border-muted/70 px-3 py-2 text-left hover:bg-v2-background-bg-layer-01"
                              classList={{ "bg-v2-background-bg-layer-01/80": active() }}
                              onClick={() => props.onSelectModel(value())}
                            >
                              <div class="min-w-0 flex-1">
                                <div class="truncate text-12-medium text-v2-text-text-base">
                                  {String(row.model_key ?? row.model ?? "")}
                                </div>
                                <div class="truncate font-mono text-[10px] text-v2-text-text-faint">
                                  {String(row.protocol ?? "")}
                                </div>
                              </div>
                              <Show when={active()}>
                                <CheckCircleIcon class="size-4 shrink-0 miao-accent-text" />
                              </Show>
                            </button>
                          )
                        }}
                      </For>
                    </div>
                  </div>

                  <p class="text-11-regular leading-relaxed text-v2-text-text-faint">
                    {desktop.t("settings.modelsHint")}
                  </p>
                </div>
              </Show>

              {/* External Tool Sync (Opt-in) */}
              <Show when={tab() === "sync"}>
                <div class="miao-tab-enter flex flex-col gap-4">
                  <div class="flex items-start justify-between gap-3 rounded-2xl border border-v2-border-border-muted/80 bg-v2-background-bg-deep/70 p-4">
                    <div class="min-w-0">
                      <div class="text-13-medium text-v2-text-text-base">{desktop.t("sync.title")}</div>
                      <p class="mt-1 text-11-regular leading-relaxed text-v2-text-text-muted">
                        {desktop.t("sync.subtitle")}
                      </p>
                    </div>
                    <button
                      type="button"
                      disabled={syncLoading() || syncRunning()}
                      class="miao-press inline-flex shrink-0 items-center gap-1.5 rounded-xl border border-v2-border-border-muted bg-v2-background-bg-base px-2.5 py-1.5 text-11-medium text-v2-text-text-base hover:bg-v2-background-bg-layer-01 disabled:opacity-50"
                      onClick={() => void loadSyncStatus()}
                    >
                      <RefreshIcon class={`size-3.5 ${syncLoading() ? "animate-spin" : ""}`} />
                      <span>{desktop.t("sync.refresh")}</span>
                    </button>
                  </div>

                  <Show when={syncError()}>
                    {(msg) => (
                      <div class="miao-rust-surface rounded-xl border px-3.5 py-2 text-11-regular">{msg()}</div>
                    )}
                  </Show>

                  <Show when={syncBanner()}>
                    {(msg) => (
                      <div class="miao-accent-surface flex items-center gap-2 rounded-xl border px-3.5 py-2 text-11-medium text-v2-text-text-base">
                        <CheckCircleIcon class="size-3.5 shrink-0 miao-accent-text" />
                        <span>{msg()}</span>
                      </div>
                    )}
                  </Show>

                  <div class="flex flex-col gap-2">
                    <For each={syncStatus()?.sources ?? []}>
                      {(src) => (
                        <div class="flex items-center justify-between gap-3 rounded-2xl border border-v2-border-border-muted/75 bg-v2-background-bg-base px-4 py-3">
                          <div class="min-w-0 flex-1">
                            <div class="flex flex-wrap items-center gap-1.5">
                              <span class="text-12-medium text-v2-text-text-base">{src.label}</span>
                              <span
                                class="rounded-full px-2 py-0.5 text-[10px] font-medium"
                                classList={{
                                  "miao-accent-pill": src.detected,
                                  "bg-v2-background-bg-layer-01 text-v2-text-text-faint": !src.detected,
                                }}
                              >
                                {src.detected ? desktop.t("sync.detected") : desktop.t("sync.notDetected")}
                              </span>
                            </div>
                            <div class="mt-0.5 text-[11px] text-v2-text-text-faint">{src.description}</div>
                            <div class="mt-1 flex flex-wrap items-center gap-2 font-mono text-[10.5px] text-v2-text-text-muted">
                              <span>{desktop.t("sync.sessions", { count: src.session_count })}</span>
                              <span>·</span>
                              <span>{desktop.t("sync.synced", { count: src.synced_count })}</span>
                              <Show when={src.rule_count > 0}>
                                <span>·</span>
                                <span>{desktop.t("sync.rules", { count: src.rule_count })}</span>
                              </Show>
                            </div>
                          </div>
                          <button
                            type="button"
                            role="switch"
                            aria-checked={src.enabled}
                            disabled={syncRunning()}
                            class="miao-press inline-flex shrink-0 items-center gap-2 rounded-full border px-2.5 py-1 text-11-medium transition-colors disabled:opacity-45"
                            style={{
                              background: src.enabled ? "var(--miao-accent, #d4551d)" : "transparent",
                              "border-color": src.enabled ? "var(--miao-accent, #d4551d)" : "var(--v2-border-strong, #8886)",
                              color: src.enabled ? "#ffffff" : "var(--v2-text-muted, inherit)",
                            }}
                            onClick={() => void toggleSyncSource(src.id)}
                          >
                            <span
                              class="inline-flex items-center justify-center rounded-full"
                              style={{
                                width: "16px",
                                height: "16px",
                                background: src.enabled ? "#ffffff" : "transparent",
                                border: src.enabled ? "none" : "1.5px solid currentColor",
                                color: src.enabled ? "var(--miao-accent, #d4551d)" : "transparent",
                              }}
                            >
                              <Show when={src.enabled}>
                                <svg
                                  viewBox="0 0 12 12"
                                  fill="none"
                                  stroke="currentColor"
                                  stroke-width="2"
                                  stroke-linecap="round"
                                  stroke-linejoin="round"
                                  style={{ width: "10px", height: "10px" }}
                                  aria-hidden="true"
                                >
                                  <path d="M2.5 6.2L5 8.7L9.5 3.5" />
                                </svg>
                              </Show>
                            </span>
                            <span>{src.enabled ? desktop.t("sync.selected") : desktop.t("sync.unselected")}</span>
                          </button>
                        </div>
                      )}
                    </For>
                  </div>

                  <Show when={syncStatus()}>
                    {(st) => (
                      <div class="flex flex-col gap-2.5 border-t border-v2-border-border-muted/60 pt-3">
                        <label class="flex cursor-pointer items-center justify-between gap-3 text-12-regular text-v2-text-text-muted">
                          <span>{desktop.t("sync.autoStartup")}</span>
                          <input
                            type="checkbox"
                            checked={st().config.auto_sync_on_startup}
                            onChange={(event) =>
                              void updateSyncOption({ autoSyncOnStartup: event.currentTarget.checked })
                            }
                          />
                        </label>
                        <label class="flex cursor-pointer items-center justify-between gap-3 text-12-regular text-v2-text-text-muted">
                          <span>{desktop.t("sync.includeMemories")}</span>
                          <input
                            type="checkbox"
                            checked={st().config.sync_memories}
                            onChange={(event) =>
                              void updateSyncOption({ syncMemories: event.currentTarget.checked })
                            }
                          />
                        </label>
                        <div class="flex items-center justify-between gap-3 pt-1">
                          <span class="text-11-regular text-v2-text-text-faint">
                            {st().config.enabled.length === 0
                              ? desktop.t("sync.noneEnabled")
                              : desktop.t("sync.readyToSync", { count: st().config.enabled.length })}
                          </span>
                          <button
                            type="button"
                            disabled={syncRunning() || st().config.enabled.length === 0}
                            class="miao-press inline-flex shrink-0 items-center gap-1.5 rounded-xl bg-v2-text-text-base px-3.5 py-2 text-12-medium text-v2-background-bg-base hover:opacity-90 disabled:opacity-40"
                            onClick={() => void runSyncSources()}
                          >
                            <RefreshIcon class={`size-3.5 ${syncRunning() ? "animate-spin" : ""}`} />
                            <span>{syncRunning() ? desktop.t("sync.running") : desktop.t("sync.runNow")}</span>
                          </button>
                        </div>
                      </div>
                    )}
                  </Show>

                  {/* External ACP Agent Host & Capability Honesty */}
                  <Show when={props.onAcpList}>
                    <div class="mt-2 flex flex-col gap-3 border-t border-v2-border-border-muted/70 pt-4">
                      <div class="flex items-start justify-between gap-3">
                        <div>
                          <div class="flex items-center gap-2 text-12-medium text-v2-text-text-base">
                            <span>External ACP Agents</span>
                            <span class="rounded-full border border-v2-border-border-muted px-2 py-0.5 text-[10px] font-medium text-v2-text-text-muted">
                              BYO Subscription · Isolated Subprocess
                            </span>
                          </div>
                          <div class="mt-0.5 text-[11px] text-v2-text-text-faint">
                            Runs external ACP agents without API keys; undeclared capabilities stay visibly disabled rather than simulated.
                          </div>
                        </div>
                        <button
                          type="button"
                          disabled={acpBusy()}
                          class="miao-press inline-flex shrink-0 items-center gap-1 rounded-xl border border-v2-border-border-muted bg-v2-background-bg-base px-2.5 py-1.5 text-11-medium text-v2-text-text-base hover:bg-v2-background-bg-layer-01 disabled:opacity-50"
                          onClick={() => void loadAcpList()}
                        >
                          <RefreshIcon class={`size-3 ${acpBusy() ? "animate-spin" : ""}`} />
                          <span>Refresh</span>
                        </button>
                      </div>

                      <Show when={acpError()}>
                        {(msg) => (
                          <div class="miao-rust-surface rounded-xl border px-3 py-2 text-11-regular">
                            {msg()}
                          </div>
                        )}
                      </Show>

                      <Show when={(acpData()?.agents.length ?? 0) > 0}>
                        <div class="flex flex-col gap-2">
                          <For each={acpData()?.agents ?? []}>
                            {(agent) => {
                              const probe = () => acpProbes()[agent.name]
                              const matrix = () => resolveHonestyMatrix(probe())
                              return (
                                <div class="flex flex-col gap-2 rounded-2xl border border-v2-border-border-muted/80 bg-v2-background-bg-base px-4 py-3">
                                  <div class="flex items-center justify-between gap-2">
                                    <div class="min-w-0 flex-1">
                                      <div class="flex flex-wrap items-center gap-1.5">
                                        <span class="text-12-medium text-v2-text-text-base">
                                          {agent.name}
                                        </span>
                                        <span class="rounded-full bg-v2-background-bg-layer-01 px-2 py-0.5 text-[10px] font-medium text-v2-text-text-muted">
                                          External ACP · {trustBadgeLabel(agent.trust)}
                                        </span>
                                        <span
                                          class="rounded-full px-2 py-0.5 text-[10px] font-medium"
                                          classList={{
                                            "miao-accent-pill": agent.available_on_path || agent.installed,
                                            "bg-v2-background-bg-layer-01 text-v2-text-text-faint":
                                              !agent.available_on_path && !agent.installed,
                                          }}
                                        >
                                          {agent.installed
                                            ? `Installed ${agent.version ?? "latest"}`
                                            : agent.available_on_path
                                              ? "Ready on PATH"
                                              : "Binary not found"}
                                        </span>
                                      </div>
                                      <div class="mt-0.5 truncate font-mono text-[10.5px] text-v2-text-text-faint">
                                        {agent.command.join(" ")}
                                      </div>
                                    </div>
                                    <div class="flex shrink-0 items-center gap-1.5">
                                      <Show when={props.onAcpChat && (agent.available_on_path || agent.installed)}>
                                        <button
                                          type="button"
                                          disabled={acpBusy()}
                                          class="miao-press rounded-lg miao-accent-bg px-2.5 py-1 text-[11px] font-medium text-white hover:opacity-90 disabled:opacity-45"
                                          onClick={() => {
                                            props.onAcpChat?.(agent.name)
                                            props.onClose()
                                          }}
                                        >
                                          {desktop.isZh() ? "对话" : "Chat"}
                                        </button>
                                      </Show>
                                      <button
                                        type="button"
                                        disabled={acpBusy()}
                                        class="miao-press rounded-lg border border-v2-border-border-muted px-2.5 py-1 text-[11px] font-medium text-v2-text-text-base hover:bg-v2-background-bg-layer-01 disabled:opacity-45"
                                        onClick={() => void probeAcpAgent(agent.name)}
                                      >
                                        Probe
                                      </button>
                                      <button
                                        type="button"
                                        disabled={acpBusy()}
                                        class="miao-press rounded-lg border border-v2-border-border-muted px-2.5 py-1 text-[11px] font-medium text-v2-text-text-muted hover:bg-v2-background-bg-layer-01 disabled:opacity-45"
                                        onClick={() => void removeAcpAgent(agent.name)}
                                      >
                                        Remove
                                      </button>
                                    </div>
                                  </div>

                                  <Show when={probe()?.error}>
                                    {(err) => (
                                      <div class="text-[11px] text-v2-text-text-faint">
                                        Probe error: {err()}
                                      </div>
                                    )}
                                  </Show>

                                  <div class="grid grid-cols-2 gap-1.5 pt-1">
                                    <For each={matrix()}>
                                      {(cap) => (
                                        <div
                                          title={cap.disabled_reason ?? cap.label}
                                          class="rounded-xl border border-v2-border-border-muted/65 px-2.5 py-1.5 text-[10.5px]"
                                          classList={{
                                            "bg-v2-background-bg-deep/50 text-v2-text-text-base":
                                              cap.supported,
                                            "bg-v2-background-bg-layer-01/40 text-v2-text-text-faint opacity-60":
                                              !cap.supported,
                                          }}
                                        >
                                          <div class="flex items-center justify-between gap-1 font-medium">
                                            <span>{cap.label}</span>
                                            <span>{cap.supported ? "Supported" : "Unavailable"}</span>
                                          </div>
                                          <Show when={!cap.supported && cap.disabled_reason}>
                                            {(reason) => (
                                              <div class="mt-0.5 text-[10px] leading-tight">
                                                {reason()}
                                              </div>
                                            )}
                                          </Show>
                                        </div>
                                      )}
                                    </For>
                                  </div>
                                </div>
                              )
                            }}
                          </For>
                        </div>
                      </Show>

                      <Show when={(acpData()?.catalog.length ?? 0) > 0}>
                        <div class="flex flex-col gap-1.5">
                          <div class="text-[11px] font-medium text-v2-text-text-muted">
                            ACP Registry Catalog
                          </div>
                          <div class="grid grid-cols-2 gap-2">
                            <For each={acpData()?.catalog ?? []}>
                              {(cat) => {
                                const alreadyAdded = () =>
                                  (acpData()?.agents ?? []).some((a) => a.name === cat.id)
                                return (
                                  <div class="flex items-center justify-between gap-2 rounded-xl border border-v2-border-border-muted/70 bg-v2-background-bg-deep/40 px-3 py-2">
                                    <div class="min-w-0 flex-1">
                                      <div class="flex items-center gap-1.5 text-11-medium text-v2-text-text-base">
                                        <span class="truncate">{cat.name}</span>
                                        <span class="rounded-full bg-v2-background-bg-layer-01 px-1.5 py-0.5 text-[9.5px] text-v2-text-text-muted">
                                          {trustBadgeLabel(cat.trust)}
                                        </span>
                                        <Show when={cat.available_on_path}>
                                          <span class="miao-accent-pill rounded-full px-1.5 py-0.5 text-[9.5px]">
                                            {desktop.isZh() ? "已安装" : "Ready"}
                                          </span>
                                        </Show>
                                      </div>
                                      <div class="mt-0.5 truncate font-mono text-[10px] text-v2-text-text-faint">
                                        {cat.command.join(" ")}
                                      </div>
                                    </div>
                                    <div class="flex shrink-0 items-center gap-1">
                                      <Show when={props.onAcpChat && cat.available_on_path}>
                                        <button
                                          type="button"
                                          disabled={acpBusy()}
                                          class="miao-press rounded-lg miao-accent-bg px-2 py-1 text-[10.5px] font-medium text-white hover:opacity-90 disabled:opacity-45"
                                          onClick={() => {
                                            props.onAcpChat?.(cat.id)
                                            props.onClose()
                                          }}
                                        >
                                          {desktop.isZh() ? "对话" : "Chat"}
                                        </button>
                                      </Show>
                                      <button
                                        type="button"
                                        disabled={acpBusy() || alreadyAdded()}
                                        class="miao-press shrink-0 rounded-lg border border-v2-border-border-muted px-2 py-1 text-[10.5px] font-medium text-v2-text-text-base hover:bg-v2-background-bg-layer-01 disabled:opacity-45"
                                        onClick={() => void addCatalogAcp(cat.id)}
                                      >
                                        {alreadyAdded() ? "Added" : "Add"}
                                      </button>
                                    </div>
                                  </div>
                                )
                              }}
                            </For>
                          </div>
                        </div>
                      </Show>
                    </div>
                  </Show>
                </div>
              </Show>

              {/* Software Updates */}
              <Show when={tab() === "updates"}>
                <div class="miao-tab-enter flex flex-col gap-4">
                  <div class="flex items-center justify-between gap-4 rounded-2xl border border-v2-border-border-muted/80 bg-v2-background-bg-deep/70 p-4">
                    <div class="flex items-center gap-3">
                      <MiaoCatIcon class="size-9 shrink-0" />
                      <div>
                        <div class="text-13-medium text-v2-text-text-base">MiaoDesktop</div>
                        <div class="mt-0.5 font-mono text-[11px] text-v2-text-text-faint">
                          {desktop.t("settings.currentVersion")} v{props.appInfo?.version ?? "0.5.38"}
                          <Show when={props.appInfo?.platform}>
                            {` · ${props.appInfo?.platform}/${props.appInfo?.arch}`}
                          </Show>
                        </div>
                      </div>
                    </div>
                    <button
                      type="button"
                      disabled={checking()}
                      class="miao-press inline-flex items-center gap-1.5 rounded-xl border border-v2-border-border-muted bg-v2-background-bg-base px-3 py-1.5 text-11-medium text-v2-text-text-base hover:bg-v2-background-bg-layer-01 disabled:opacity-50"
                      onClick={() => void runCheckUpdate()}
                    >
                      <RefreshIcon class={`size-3.5 ${checking() ? "animate-spin" : ""}`} />
                      {checking() ? desktop.t("settings.checking") : desktop.t("settings.checkUpdate")}
                    </button>
                  </div>

                  <Show when={updateError()}>
                    {(msg) => (
                      <div class="miao-rust-surface rounded-xl border px-3.5 py-2.5 text-11-regular">
                        {msg()}
                      </div>
                    )}
                  </Show>

                  <Show when={updateInfo()}>
                    {(info) => (
                      <div class="miao-tab-enter flex flex-col gap-3 rounded-2xl border border-v2-border-border-muted/80 p-4">
                        <div class="flex items-center justify-between gap-2">
                          <div class="flex items-center gap-2">
                            <CheckCircleIcon
                              class={`size-4 ${info().has_update ? "miao-accent-text" : "text-v2-text-text-base"}`}
                            />
                            <span class="text-12-medium text-v2-text-text-base">
                              {info().has_update ? desktop.t("settings.updateAvailable") : desktop.t("settings.upToDate")}
                            </span>
                          </div>
                          <span class="font-mono text-11-medium text-v2-text-text-muted">
                            v{info().latest_version || info().current_version}
                          </span>
                        </div>

                        <Show when={info().notes}>
                          {(notes) => (
                            <pre class="max-h-40 overflow-y-auto whitespace-pre-wrap rounded-xl bg-v2-background-bg-deep p-3 font-mono text-[11px] leading-relaxed text-v2-text-text-muted">
                              {notes()}
                            </pre>
                          )}
                        </Show>

                        <div class="flex flex-wrap items-center gap-2 pt-1">
                          <Show when={info().download_url}>
                            {(url) => (
                              <button
                                type="button"
                                disabled={installing()}
                                class="miao-press inline-flex items-center gap-1.5 rounded-xl bg-v2-text-text-base px-3.5 py-2 text-12-medium text-v2-background-bg-base hover:opacity-90 disabled:opacity-50"
                                onClick={() => void runInstallUpdate(url())}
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
                            class="miao-press inline-flex items-center gap-1.5 rounded-xl border border-v2-border-border-muted px-3 py-2 text-12-medium text-v2-text-text-muted hover:bg-v2-background-bg-layer-01 hover:text-v2-text-text-base"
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
                <div class="miao-tab-enter flex flex-col divide-y divide-v2-border-border-muted/50">
                  <For each={shortcuts()}>
                    {([key, label]) => (
                      <div class="flex items-center justify-between gap-4 py-2.5 text-12-regular">
                        <span class="text-v2-text-text-muted">{label}</span>
                        <kbd class="rounded-lg border border-v2-border-border-muted bg-v2-background-bg-deep px-2 py-0.5 font-mono text-[11px] text-v2-text-text-base">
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

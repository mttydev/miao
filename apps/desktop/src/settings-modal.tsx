import type { EngineModelRow, EngineProviderCatalogRow } from "@miao/app"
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

export type SettingsTab = "general" | "providers" | "models" | "updates" | "shortcuts"

export function SettingsModal(props: {
  open: boolean
  initialTab?: SettingsTab
  onClose: () => void
  workspace?: string
  mode: "build" | "plan"
  autoApprove: boolean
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

  createEffect(() => {
    if (!props.open) return
    if (props.initialTab) setTab(props.initialTab)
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

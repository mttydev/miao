import type { EngineModelRow, EngineProviderCatalogRow } from "@miao/app"
import { For, Show, createEffect, createMemo, createSignal, onCleanup } from "solid-js"
import { useDesktopText } from "./i18n"
import {
  AlertCircleIcon,
  CheckCircleIcon,
  CopyIcon,
  ExternalLinkIcon,
  EyeIcon,
  EyeOffIcon,
  KeyIcon,
  PlugIcon,
  PlusIcon,
  ProviderIcon,
  RefreshIcon,
  SearchIcon,
  SparklesIcon,
  TrashIcon,
  XIcon,
} from "./icons"
import {
  POPULAR_PROVIDER_PRESETS,
  extractRowProvider,
  filterCatalogModels,
  filterProviderDirectory,
  parseCustomModelIds,
} from "./model-search"
import {
  pickAutoSyncedWalletModel,
  readCachedMiaoWallet,
  summarizeMiaoWallet,
  writeCachedMiaoWallet,
} from "./wallet"

export type StoredCredentialSummary = {
  id: string
  integration: string
  label: string
  kind: string
  method_id?: string | null
  account_id?: string | null
  expired: boolean
  active: boolean
}

export type CustomProviderConfig = {
  id: string
  api_type: string
  base_url?: string | null
  models: string[]
}

export type OAuthStartResult = {
  flow_id: string
  provider: string
  verification_url: string
  user_code: string
  interval_ms: number
  expires_in_secs: number
}

export type OAuthPollResult = {
  status: "pending" | "completed" | "expired" | "error" | string
  integration?: string | null
  account_id?: string | null
  interval_ms?: number | null
  message?: string | null
}

export type MiaoAccountStatus = {
  connected: boolean
  user_name?: string | null
  hub_url: string
  currency: string
  used: number
  limit?: number | null
  models: string[]
  topup_url: string
  source: string
  newly_synced: boolean
}

export type ProviderBridge = {
  listStoredCredentials: () => Promise<StoredCredentialSummary[]>
  listCustomProviders: () => Promise<CustomProviderConfig[]>
  saveProviderApiKey: (input: {
    integration: string
    apiKey: string
    label?: string
    baseUrl?: string
    apiType?: "openai" | "anthropic"
    customModels?: string[]
  }) => Promise<void>
  removeProviderCredential: (integration: string, credentialId?: string) => Promise<number>
  startProviderOAuth: (provider: "openai" | "github-copilot") => Promise<OAuthStartResult>
  pollProviderOAuth: (flowId: string, label?: string) => Promise<OAuthPollResult>
  cancelProviderOAuth: (flowId: string) => Promise<void>
  syncMiaoAccountWallet: () => Promise<MiaoAccountStatus>
  loginMiaoAccountGithub: () => Promise<MiaoAccountStatus>
  loginMiaoAccountEmail: (email: string, password: string) => Promise<MiaoAccountStatus>
  loginMiaoAccountPhone: (phone: string, password: string) => Promise<MiaoAccountStatus>
  logoutMiaoAccountWallet: () => Promise<void>
  openExternalUrl: (url: string) => Promise<void>
  reloadEngine: () => Promise<void>
}

type KeyFormState = {
  mode: "preset" | "custom"
  integration: string
  displayName: string
  keyPlaceholder: string
  apiKey: string
  label: string
  showKey: boolean
  showAdvanced: boolean
  apiType: "openai" | "anthropic"
  baseUrl: string
  customModels: string
}

type OAuthModalState = {
  provider: "openai" | "github-copilot"
  title: string
  starting: boolean
  session?: OAuthStartResult
  statusText?: string
  error?: string
  copied: boolean
}

export function ProvidersPanel(props: {
  active: boolean
  bridge: ProviderBridge
  providerCatalog: EngineProviderCatalogRow[]
  models: EngineModelRow[]
  currentModelValue: string
  rowValue: (row: EngineModelRow) => string
  onSelectModel?: (value: string) => void
  onRefreshCatalog?: () => Promise<void>
  onOpenConfigDir?: () => void
  onWalletChange?: (wallet: MiaoAccountStatus | undefined) => void
}) {
  const desktop = useDesktopText()
  const [credentials, setCredentials] = createSignal<StoredCredentialSummary[]>([])
  const [customProviders, setCustomProviders] = createSignal<CustomProviderConfig[]>([])
  const [loading, setLoading] = createSignal(false)
  const [saving, setSaving] = createSignal(false)
  const [reloading, setReloading] = createSignal(false)
  const [query, setQuery] = createSignal("")
  const [notice, setNotice] = createSignal<{ tone: "ok" | "error"; text: string }>()
  const [confirmRemoveId, setConfirmRemoveId] = createSignal<string>()
  const [keyForm, setKeyForm] = createSignal<KeyFormState>()
  const [oauth, setOauth] = createSignal<OAuthModalState>()
  const [miaoWallet, setMiaoWallet] = createSignal<MiaoAccountStatus | undefined>(readCachedMiaoWallet())
  const [miaoBusy, setMiaoBusy] = createSignal(false)
  const [miaoPwdOpen, setMiaoPwdOpen] = createSignal(false)
  const [miaoAccountInput, setMiaoAccountInput] = createSignal("")
  const [miaoPasswordInput, setMiaoPasswordInput] = createSignal("")

  const applyMiaoWallet = (next: MiaoAccountStatus | undefined) => {
    setMiaoWallet(next)
    writeCachedMiaoWallet(next)
    props.onWalletChange?.(next)
  }

  let pollTimer: ReturnType<typeof setTimeout> | undefined
  let activeFlowId: string | undefined

  const stopPolling = (cancelRemote = false) => {
    if (pollTimer !== undefined) {
      clearTimeout(pollTimer)
      pollTimer = undefined
    }
    const flowId = activeFlowId
    activeFlowId = undefined
    if (cancelRemote && flowId) {
      void props.bridge.cancelProviderOAuth(flowId).catch(() => {})
    }
  }

  onCleanup(() => stopPolling(true))

  const refreshAll = async () => {
    setLoading(true)
    try {
      const [creds, customs, wallet] = await Promise.all([
        props.bridge.listStoredCredentials().catch(() => []),
        props.bridge.listCustomProviders().catch(() => []),
        props.bridge.syncMiaoAccountWallet().catch(() => undefined),
      ])
      setCredentials(creds)
      setCustomProviders(customs)
      if (wallet) {
        applyMiaoWallet(wallet)
      }
      if (wallet?.newly_synced) {
        await props.bridge.reloadEngine().catch(() => {})
      }
      await props.onRefreshCatalog?.().catch(() => {})
    } finally {
      setLoading(false)
    }
  }

  const handleMiaoGithubLogin = async () => {
    setMiaoBusy(true)
    setNotice(undefined)
    try {
      const res = await props.bridge.loginMiaoAccountGithub()
      applyMiaoWallet(res)
      setMiaoPwdOpen(false)
      await triggerReload(desktop.t("providers.miaoWalletSynced"))
      const picked = pickAutoSyncedWalletModel(res, props.models, props.currentModelValue, props.rowValue, true)
      if (picked) props.onSelectModel?.(picked)
    } catch (err) {
      setNotice({ tone: "error", text: err instanceof Error ? err.message : String(err) })
    } finally {
      setMiaoBusy(false)
    }
  }

  const handleMiaoPasswordLogin = async (event: SubmitEvent) => {
    event.preventDefault()
    if (miaoBusy()) return
    const account = miaoAccountInput().trim()
    const password = miaoPasswordInput()
    if (!account || !password) {
      setNotice({
        tone: "error",
        text: desktop.isZh() ? "请输入邮箱或手机号以及密码" : "Please enter your email or phone and password",
      })
      return
    }
    setMiaoBusy(true)
    setNotice(undefined)
    try {
      const res = account.includes("@")
        ? await props.bridge.loginMiaoAccountEmail(account, password)
        : await props.bridge.loginMiaoAccountPhone(account, password)
      applyMiaoWallet(res)
      setMiaoPasswordInput("")
      setMiaoPwdOpen(false)
      await triggerReload(desktop.t("providers.miaoWalletSynced"))
      const picked = pickAutoSyncedWalletModel(res, props.models, props.currentModelValue, props.rowValue, true)
      if (picked) props.onSelectModel?.(picked)
    } catch (err) {
      setNotice({ tone: "error", text: err instanceof Error ? err.message : String(err) })
    } finally {
      setMiaoBusy(false)
    }
  }

  const handleMiaoSync = async () => {
    setMiaoBusy(true)
    setNotice(undefined)
    try {
      const res = await props.bridge.syncMiaoAccountWallet()
      applyMiaoWallet(res)
      if (res.connected) {
        await triggerReload(desktop.t("providers.miaoWalletSynced"))
      }
    } catch (err) {
      setNotice({ tone: "error", text: err instanceof Error ? err.message : String(err) })
    } finally {
      setMiaoBusy(false)
    }
  }

  const handleMiaoLogout = async () => {
    setMiaoBusy(true)
    setNotice(undefined)
    try {
      await props.bridge.logoutMiaoAccountWallet()
      applyMiaoWallet(undefined)
      await triggerReload(desktop.t("providers.miaoWalletLoggedOut"))
    } catch (err) {
      setNotice({ tone: "error", text: err instanceof Error ? err.message : String(err) })
    } finally {
      setMiaoBusy(false)
    }
  }

  createEffect(() => {
    if (props.active) {
      void refreshAll()
    } else {
      stopPolling(true)
      setOauth(undefined)
      setConfirmRemoveId(undefined)
    }
  })

  const credentialsByIntegration = createMemo(() => {
    const map = new Map<string, StoredCredentialSummary[]>()
    for (const item of credentials()) {
      const list = map.get(item.integration) ?? []
      list.push(item)
      map.set(item.integration, list)
    }
    return map
  })

  const customByIntegration = createMemo(() => {
    const map = new Map<string, CustomProviderConfig>()
    for (const item of customProviders()) {
      map.set(item.id, item)
    }
    return map
  })

  const oauthCredFor = (provider: "openai" | "github-copilot") =>
    (credentialsByIntegration().get(provider) ?? []).find((c) => c.kind === "oauth")

  const directory = createMemo(() => {
    const base = filterProviderDirectory(props.providerCatalog, query())
    const seen = new Set(base.map((item) => item.id))
    const extras: typeof base = []
    for (const cred of credentials()) {
      if (seen.has(cred.integration)) continue
      seen.add(cred.integration)
      const custom = customByIntegration().get(cred.integration)
      const q = query().trim().toLowerCase()
      if (!q || cred.integration.toLowerCase().includes(q)) {
        extras.push({
          id: cred.integration,
          name: cred.integration,
          models: custom?.models.length ?? 0,
          configured: true,
          accounts: (credentialsByIntegration().get(cred.integration) ?? []).length,
        })
      }
    }
    return [...extras, ...base]
  })

  const connectedProviders = createMemo(() => {
    const connectedIds = new Set<string>()
    for (const item of props.providerCatalog) {
      if (item.configured) connectedIds.add(item.id)
    }
    for (const cred of credentials()) {
      connectedIds.add(cred.integration)
    }
    return directory().filter((item) => connectedIds.has(item.id))
  })

  const availableProviders = createMemo(() => {
    const connected = new Set(connectedProviders().map((item) => item.id))
    return directory().filter((item) => !connected.has(item.id))
  })

  const matchedModels = createMemo(() => {
    const q = query().trim()
    if (!q) return []
    return filterCatalogModels(props.models, q).slice(0, 12)
  })

  const openPresetKeyForm = (providerId: string, displayName?: string) => {
    const preset = POPULAR_PROVIDER_PRESETS.find((p) => p.id === providerId)
    const custom = customByIntegration().get(providerId)
    setNotice(undefined)
    setKeyForm({
      mode: "preset",
      integration: providerId,
      displayName: displayName ?? preset?.name ?? providerId,
      keyPlaceholder: preset?.keyPlaceholder ?? "sk-...",
      apiKey: "",
      label: "",
      showKey: false,
      showAdvanced: Boolean(custom?.base_url || custom?.models.length),
      apiType: custom?.api_type === "anthropic" ? "anthropic" : (preset?.defaultApiType ?? "openai"),
      baseUrl: custom?.base_url ?? preset?.defaultBaseUrl ?? "",
      customModels: custom?.models.join(", ") ?? "",
    })
  }

  const openCustomForm = () => {
    setNotice(undefined)
    setKeyForm({
      mode: "custom",
      integration: "",
      displayName: desktop.t("providers.customTitle"),
      keyPlaceholder: "sk-...",
      apiKey: "",
      label: "",
      showKey: false,
      showAdvanced: true,
      apiType: "openai",
      baseUrl: "",
      customModels: "",
    })
  }

  const triggerReload = async (successText: string) => {
    setReloading(true)
    try {
      await props.bridge.reloadEngine()
      await refreshAll()
      setNotice({ tone: "ok", text: successText })
    } catch (cause) {
      setNotice({
        tone: "error",
        text: cause instanceof Error ? cause.message : String(cause),
      })
    } finally {
      setReloading(false)
    }
  }

  const submitKeyForm = async (event: SubmitEvent) => {
    event.preventDefault()
    const form = keyForm()
    if (!form || saving()) return
    const integration = form.integration.trim().toLowerCase()
    const apiKey = form.apiKey.trim()
    if (!integration) {
      setNotice({ tone: "error", text: desktop.t("providers.errProviderId") })
      return
    }
    if (!apiKey) {
      setNotice({ tone: "error", text: desktop.t("providers.errApiKey") })
      return
    }
    const customModels = parseCustomModelIds(form.customModels)
    setSaving(true)
    setNotice(undefined)
    try {
      await props.bridge.saveProviderApiKey({
        integration,
        apiKey,
        label: form.label.trim() || undefined,
        baseUrl: form.baseUrl.trim() || undefined,
        apiType: form.apiType,
        customModels: customModels.length > 0 ? customModels : undefined,
      })
      setKeyForm(undefined)
      await triggerReload(desktop.t("providers.savedReloaded", { provider: form.displayName || integration }))
    } catch (cause) {
      setNotice({
        tone: "error",
        text: cause instanceof Error ? cause.message : String(cause),
      })
    } finally {
      setSaving(false)
    }
  }

  const removeCredential = async (integration: string, credentialId?: string) => {
    setConfirmRemoveId(undefined)
    setSaving(true)
    setNotice(undefined)
    try {
      if (integration === "miao-cn") {
        await props.bridge.logoutMiaoAccountWallet()
        applyMiaoWallet(undefined)
      } else {
        await props.bridge.removeProviderCredential(integration, credentialId)
      }
      await triggerReload(desktop.t("providers.removedReloaded", { provider: integration }))
    } catch (cause) {
      setNotice({
        tone: "error",
        text: cause instanceof Error ? cause.message : String(cause),
      })
    } finally {
      setSaving(false)
    }
  }

  const scheduleOAuthPoll = (flowId: string, delayMs: number) => {
    if (activeFlowId !== flowId) return
    pollTimer = setTimeout(async () => {
      if (activeFlowId !== flowId) return
      try {
        const res = await props.bridge.pollProviderOAuth(flowId)
        if (activeFlowId !== flowId) return
        if (res.status === "completed") {
          stopPolling(false)
          const providerName = oauth()?.title ?? res.integration ?? "OAuth"
          setOauth(undefined)
          await triggerReload(desktop.t("providers.oauthConnected", { provider: providerName }))
          return
        }
        if (res.status === "expired" || res.status === "error") {
          stopPolling(false)
          setOauth((prev) =>
            prev
              ? {
                  ...prev,
                  error: res.message || desktop.t("providers.oauthFailed"),
                }
              : prev,
          )
          return
        }
        const nextDelay = Math.max(2500, res.interval_ms ?? delayMs)
        scheduleOAuthPoll(flowId, nextDelay)
      } catch (cause) {
        if (activeFlowId !== flowId) return
        setOauth((prev) =>
          prev
            ? {
                ...prev,
                error: cause instanceof Error ? cause.message : String(cause),
              }
            : prev,
        )
        stopPolling(false)
      }
    }, delayMs)
  }

  const startOAuth = async (provider: "openai" | "github-copilot") => {
    stopPolling(true)
    const title = provider === "openai" ? "OpenAI (ChatGPT)" : "GitHub Copilot"
    setNotice(undefined)
    setOauth({
      provider,
      title,
      starting: true,
      copied: false,
    })
    try {
      const session = await props.bridge.startProviderOAuth(provider)
      activeFlowId = session.flow_id
      setOauth({
        provider,
        title,
        starting: false,
        session,
        statusText: desktop.t("providers.oauthWaiting"),
        copied: false,
      })
      scheduleOAuthPoll(session.flow_id, Math.max(3000, session.interval_ms || 5000))
    } catch (cause) {
      setOauth({
        provider,
        title,
        starting: false,
        error: cause instanceof Error ? cause.message : String(cause),
        copied: false,
      })
    }
  }

  const closeOAuth = () => {
    stopPolling(true)
    setOauth(undefined)
  }

  const copyOAuthCode = () => {
    const code = oauth()?.session?.user_code
    if (!code) return
    void navigator.clipboard.writeText(code).catch(() => {})
    setOauth((prev) => (prev ? { ...prev, copied: true } : prev))
    setTimeout(() => {
      setOauth((prev) => (prev ? { ...prev, copied: false } : prev))
    }, 1800)
  }

  return (
    <div class="miao-tab-enter flex flex-col gap-4">
      {/* Status Banner */}
      <Show when={notice()}>
        {(item) => (
          <div
            class="flex items-center justify-between gap-2 rounded-xl border px-3 py-2 text-11-medium"
            classList={{
              "miao-accent-surface": item().tone === "ok",
              "miao-rust-surface": item().tone === "error",
            }}
          >
            <div class="flex min-w-0 items-center gap-2">
              <Show when={item().tone === "ok"} fallback={<AlertCircleIcon class="size-3.5 shrink-0" />}>
                <CheckCircleIcon class="size-3.5 shrink-0 miao-accent-text" />
              </Show>
              <span class="truncate">{item().text}</span>
            </div>
            <button
              type="button"
              class="shrink-0 opacity-70 hover:opacity-100"
              onClick={() => setNotice(undefined)}
            >
              <XIcon class="size-3.5" />
            </button>
          </div>
        )}
      </Show>

      {/* OAuth Quick Sign-In Cards (Remote-style) */}
      <div class="flex flex-col gap-2">
        <div class="flex items-center justify-between">
          <div class="flex items-center gap-1.5">
            <PlugIcon class="size-3.5 miao-accent-text" />
            <span class="miao-kicker text-v2-text-text-faint">{desktop.t("providers.oauthSection")}</span>
          </div>
          <button
            type="button"
            disabled={loading() || reloading()}
            class="miao-press inline-flex items-center gap-1 rounded-lg px-2 py-0.5 text-[10.5px] text-v2-text-text-faint hover:bg-v2-background-bg-layer-01 hover:text-v2-text-text-base disabled:opacity-40"
            onClick={() => void refreshAll()}
          >
            <RefreshIcon class={`size-3 ${loading() || reloading() ? "animate-spin" : ""}`} />
            <span>{reloading() ? desktop.t("providers.reloading") : desktop.t("providers.refresh")}</span>
          </button>
        </div>

        {/* miao.biz Unified Recharge Account (Zero API Key Setup) */}
        <div class="flex flex-col gap-2.5 rounded-xl border border-v2-border-border-strong/80 bg-v2-background-bg-deep/75 px-3.5 py-3">
          <div class="flex flex-wrap items-center justify-between gap-3">
            <div class="flex min-w-0 items-center gap-2.5">
              <span class="flex size-8 shrink-0 items-center justify-center rounded-lg border border-v2-border-border-muted/70 bg-v2-background-bg-base text-v2-text-text-base">
                <SparklesIcon class="size-4 miao-accent-text" />
              </span>
              <div class="min-w-0">
                <div class="flex items-center gap-1.5">
                  <span class="truncate text-12-medium text-v2-text-text-base">{desktop.t("providers.miaoWalletTitle")}</span>
                  <span class="rounded border border-v2-border-border-muted/80 px-1.5 py-0.2 font-mono text-[9.5px] miao-accent-text">
                    {desktop.t("providers.miaoWalletBadge")}
                  </span>
                </div>
                <div class="mt-0.5 truncate text-[10.5px] text-v2-text-text-faint">
                  <Show
                    when={miaoWallet()?.connected ? miaoWallet() : undefined}
                    fallback={desktop.t("providers.miaoWalletHint")}
                  >
                    {(wallet) => {
                      const summary = () => summarizeMiaoWallet(wallet(), desktop.isZh())
                      return (
                        <span class="miao-accent-text">
                          {`${desktop.t("providers.connected")} · ${wallet().user_name || "miao"} · ${summary().headlineLabel} ${summary().headlineAmount}`}
                        </span>
                      )
                    }}
                  </Show>
                </div>
              </div>
            </div>

            <div class="flex flex-wrap items-center gap-1.5">
              <Show
                when={miaoWallet()?.connected}
                fallback={
                  <>
                    <button
                      type="button"
                      disabled={miaoBusy() || reloading()}
                      class="miao-press rounded-lg border border-v2-border-border-muted bg-v2-background-bg-base px-2.5 py-1.5 text-11-medium text-v2-text-text-base hover:bg-v2-background-bg-layer-01 disabled:opacity-40"
                      onClick={() => setMiaoPwdOpen((v) => !v)}
                    >
                      {desktop.t("providers.miaoWalletPhone")}
                    </button>
                    <button
                      type="button"
                      disabled={miaoBusy() || reloading()}
                      class="miao-press rounded-lg miao-accent-bg px-2.5 py-1.5 text-11-medium text-white hover:opacity-90 disabled:opacity-40"
                      onClick={() => void handleMiaoGithubLogin()}
                    >
                      {miaoBusy() ? desktop.t("providers.miaoWalletSigningIn") : desktop.t("providers.miaoWalletGithub")}
                    </button>
                  </>
                }
              >
                <button
                  type="button"
                  disabled={miaoBusy() || reloading()}
                  class="miao-press rounded-lg border border-v2-border-border-muted bg-v2-background-bg-base px-2.5 py-1.5 text-11-medium text-v2-text-text-base hover:bg-v2-background-bg-layer-01 disabled:opacity-40"
                  onClick={() => void handleMiaoSync()}
                >
                  {desktop.t("providers.miaoWalletSync")}
                </button>
                <button
                  type="button"
                  class="miao-press rounded-lg miao-accent-bg px-2.5 py-1.5 text-11-medium text-white hover:opacity-90"
                  onClick={() => void props.bridge.openExternalUrl(miaoWallet()?.topup_url || "https://miao.biz/zh/account/topup/")}
                >
                  {desktop.t("providers.miaoWalletTopup")}
                </button>
                <button
                  type="button"
                  disabled={miaoBusy() || reloading()}
                  class="miao-press rounded-lg border border-v2-border-border-muted bg-v2-background-bg-base p-1.5 text-v2-text-text-faint hover:text-red-500 disabled:opacity-40"
                  title={desktop.t("providers.disconnect")}
                  onClick={() => void handleMiaoLogout()}
                >
                  <TrashIcon class="size-3.5" />
                </button>
              </Show>
            </div>
          </div>

          <Show when={!miaoWallet()?.connected && miaoPwdOpen()}>
            <form
              class="flex flex-col gap-2 border-t border-v2-border-border-muted/60 pt-2.5"
              onSubmit={(event) => void handleMiaoPasswordLogin(event)}
            >
              <div class="grid grid-cols-1 gap-2 sm:grid-cols-2">
                <input
                  type="text"
                  required
                  autocomplete="username"
                  class="rounded-lg border border-v2-border-border-muted bg-v2-background-bg-base px-2.5 py-1.5 text-12-regular outline-none placeholder:text-v2-text-text-faint focus:border-v2-border-border-strong"
                  placeholder={desktop.t("providers.miaoWalletPhonePlaceholder")}
                  value={miaoAccountInput()}
                  onInput={(e) => setMiaoAccountInput(e.currentTarget.value)}
                />
                <input
                  type="password"
                  required
                  autocomplete="current-password"
                  class="rounded-lg border border-v2-border-border-muted bg-v2-background-bg-base px-2.5 py-1.5 text-12-regular outline-none placeholder:text-v2-text-text-faint focus:border-v2-border-border-strong"
                  placeholder={desktop.t("providers.miaoWalletPwdPlaceholder")}
                  value={miaoPasswordInput()}
                  onInput={(e) => setMiaoPasswordInput(e.currentTarget.value)}
                />
              </div>
              <div class="flex flex-wrap items-center justify-between gap-2">
                <span class="text-[10.5px] text-v2-text-text-faint">
                  {desktop.t("providers.miaoWalletAccountHint")}
                </span>
                <button
                  type="submit"
                  disabled={miaoBusy() || reloading()}
                  class="miao-press shrink-0 rounded-lg miao-accent-bg px-3 py-1.5 text-11-medium text-white hover:opacity-90 disabled:opacity-40"
                >
                  {miaoBusy() ? desktop.t("providers.miaoWalletSigningIn") : desktop.t("providers.miaoWalletSubmit")}
                </button>
              </div>
            </form>
          </Show>

          <Show
            when={
              miaoWallet()?.connected &&
              typeof miaoWallet()?.limit === "number" &&
              (miaoWallet()!.limit ?? 0) - Math.max(0, miaoWallet()!.used) <= 1e-6
            }
          >
            <div class="rounded-lg border border-amber-500/35 bg-amber-500/10 px-2.5 py-1.5 text-[10.5px] leading-relaxed text-v2-text-text-muted">
              {desktop.t("providers.miaoWalletZeroBalanceHint")}
            </div>
          </Show>
        </div>

        <div class="grid grid-cols-1 gap-2 sm:grid-cols-2">
          {/* OpenAI ChatGPT OAuth */}
          <div class="flex items-center justify-between gap-3 rounded-xl border border-v2-border-border-muted/80 bg-v2-background-bg-deep/55 px-3.5 py-3">
            <div class="flex min-w-0 items-center gap-2.5">
              <span class="flex size-8 shrink-0 items-center justify-center rounded-lg border border-v2-border-border-muted/70 bg-v2-background-bg-base text-v2-text-text-base">
                <ProviderIcon provider="openai" class="size-4" />
              </span>
              <div class="min-w-0">
                <div class="flex items-center gap-1.5">
                  <span class="truncate text-12-medium text-v2-text-text-base">OpenAI</span>
                <span class="rounded border border-v2-border-border-muted/80 px-1.5 py-0.2 font-mono text-[9.5px] text-v2-text-text-faint">
                  OAuth
                </span>
              </div>
              <div class="mt-0.5 truncate text-[10.5px] text-v2-text-text-faint">
                <Show when={oauthCredFor("openai")} fallback={desktop.t("providers.openaiOAuthHint")}>
                  {(cred) => (
                    <span class="miao-accent-text">
                      {cred().expired
                        ? desktop.t("providers.expired")
                        : cred().account_id
                          ? `${desktop.t("providers.connected")} · ${cred().account_id!.slice(0, 12)}`
                          : desktop.t("providers.connected")}
                    </span>
                  )}
                </Show>
              </div>
              </div>
            </div>
            <button
              type="button"
              disabled={saving() || reloading()}
              class="miao-press shrink-0 rounded-lg px-2.5 py-1.5 text-11-medium transition-opacity disabled:opacity-40"
              classList={{
                "miao-accent-bg text-white hover:opacity-90": !oauthCredFor("openai"),
                "border border-v2-border-border-muted bg-v2-background-bg-base text-v2-text-text-base hover:bg-v2-background-bg-layer-01":
                  Boolean(oauthCredFor("openai")),
              }}
              onClick={() => void startOAuth("openai")}
            >
              {oauthCredFor("openai") ? desktop.t("providers.reauth") : desktop.t("providers.oauthLogin")}
            </button>
          </div>

          {/* GitHub Copilot OAuth */}
          <div class="flex items-center justify-between gap-3 rounded-xl border border-v2-border-border-muted/80 bg-v2-background-bg-deep/55 px-3.5 py-3">
            <div class="flex min-w-0 items-center gap-2.5">
              <span class="flex size-8 shrink-0 items-center justify-center rounded-lg border border-v2-border-border-muted/70 bg-v2-background-bg-base text-v2-text-text-base">
                <ProviderIcon provider="github-copilot" class="size-4" />
              </span>
              <div class="min-w-0">
                <div class="flex items-center gap-1.5">
                  <span class="truncate text-12-medium text-v2-text-text-base">GitHub Copilot</span>
                  <span class="rounded border border-v2-border-border-muted/80 px-1.5 py-0.2 font-mono text-[9.5px] text-v2-text-text-faint">
                    OAuth
                  </span>
                </div>
                <div class="mt-0.5 truncate text-[10.5px] text-v2-text-text-faint">
                  <Show when={oauthCredFor("github-copilot")} fallback={desktop.t("providers.copilotOAuthHint")}>
                    <span class="miao-accent-text">{desktop.t("providers.connected")}</span>
                  </Show>
                </div>
              </div>
            </div>
            <button
              type="button"
              disabled={saving() || reloading()}
              class="miao-press shrink-0 rounded-lg px-2.5 py-1.5 text-11-medium transition-opacity disabled:opacity-40"
              classList={{
                "miao-accent-bg text-white hover:opacity-90": !oauthCredFor("github-copilot"),
                "border border-v2-border-border-muted bg-v2-background-bg-base text-v2-text-text-base hover:bg-v2-background-bg-layer-01":
                  Boolean(oauthCredFor("github-copilot")),
              }}
              onClick={() => void startOAuth("github-copilot")}
            >
              {oauthCredFor("github-copilot") ? desktop.t("providers.reauth") : desktop.t("providers.oauthLogin")}
            </button>
          </div>
        </div>
      </div>

      {/* Inline API Key / Custom Provider Editor */}
      <Show when={keyForm()}>
        {(form) => (
          <form
            class="miao-tab-enter flex flex-col gap-3 rounded-2xl border border-v2-border-border-strong/80 bg-v2-background-bg-deep/80 p-4"
            onSubmit={(event) => void submitKeyForm(event)}
          >
            <div class="flex items-center justify-between gap-2">
              <div class="flex items-center gap-2">
                <ProviderIcon provider={form().integration} class="size-4 miao-accent-text" />
                <span class="text-12-medium text-v2-text-text-base">
                  {form().mode === "custom"
                    ? desktop.t("providers.customTitle")
                    : desktop.t("providers.configureProvider", { name: form().displayName })}
                </span>
              </div>
              <button
                type="button"
                class="inline-flex size-6 items-center justify-center rounded-md text-v2-text-text-faint hover:bg-v2-background-bg-layer-01 hover:text-v2-text-text-base"
                onClick={() => setKeyForm(undefined)}
              >
                <XIcon class="size-3.5" />
              </button>
            </div>

            <div class="grid grid-cols-1 gap-2.5 sm:grid-cols-2">
              <Show when={form().mode === "custom"}>
                <label class="flex flex-col gap-1">
                  <span class="text-[10.5px] font-medium text-v2-text-text-muted">
                    {desktop.t("providers.providerIdLabel")}
                  </span>
                  <input
                    type="text"
                    required
                    class="rounded-lg border border-v2-border-border-muted bg-v2-background-bg-base px-2.5 py-1.5 font-mono text-12-regular outline-none placeholder:text-v2-text-text-faint focus:border-v2-border-border-strong"
                    placeholder="my-openai-proxy"
                    value={form().integration}
                    onInput={(e) => setKeyForm((prev) => (prev ? { ...prev, integration: e.currentTarget.value } : prev))}
                  />
                </label>
              </Show>

              <label class={`flex flex-col gap-1 ${form().mode === "preset" ? "sm:col-span-2" : ""}`}>
                <span class="text-[10.5px] font-medium text-v2-text-text-muted">API Key</span>
                <div class="flex items-center rounded-lg border border-v2-border-border-muted bg-v2-background-bg-base focus-within:border-v2-border-border-strong">
                  <input
                    type={form().showKey ? "text" : "password"}
                    required
                    autocomplete="off"
                    class="min-w-0 flex-1 bg-transparent px-2.5 py-1.5 font-mono text-12-regular outline-none placeholder:text-v2-text-text-faint"
                    placeholder={form().keyPlaceholder}
                    value={form().apiKey}
                    onInput={(e) => setKeyForm((prev) => (prev ? { ...prev, apiKey: e.currentTarget.value } : prev))}
                  />
                  <button
                    type="button"
                    class="px-2 text-v2-text-text-faint hover:text-v2-text-text-base"
                    onClick={() => setKeyForm((prev) => (prev ? { ...prev, showKey: !prev.showKey } : prev))}
                  >
                    <Show when={form().showKey} fallback={<EyeIcon class="size-3.5" />}>
                      <EyeOffIcon class="size-3.5" />
                    </Show>
                  </button>
                </div>
              </label>
            </div>

            <Show when={form().mode === "preset"}>
              <button
                type="button"
                class="self-start text-[11px] font-medium text-v2-text-text-faint hover:text-v2-text-text-base"
                onClick={() => setKeyForm((prev) => (prev ? { ...prev, showAdvanced: !prev.showAdvanced } : prev))}
              >
                {form().showAdvanced ? "▾ " : "▸ "}
                {desktop.t("providers.advancedToggle")}
              </button>
            </Show>

            <Show when={form().showAdvanced}>
              <div class="grid grid-cols-1 gap-2.5 border-t border-v2-border-border-muted/60 pt-2.5 sm:grid-cols-2">
                <label class="flex flex-col gap-1 sm:col-span-2">
                  <span class="text-[10.5px] font-medium text-v2-text-text-muted">
                    {desktop.t("providers.baseUrlLabel")}
                  </span>
                  <input
                    type="url"
                    class="rounded-lg border border-v2-border-border-muted bg-v2-background-bg-base px-2.5 py-1.5 font-mono text-12-regular outline-none placeholder:text-v2-text-text-faint focus:border-v2-border-border-strong"
                    placeholder="https://api.example.com/v1"
                    value={form().baseUrl}
                    onInput={(e) => setKeyForm((prev) => (prev ? { ...prev, baseUrl: e.currentTarget.value } : prev))}
                  />
                </label>

                <label class="flex flex-col gap-1">
                  <span class="text-[10.5px] font-medium text-v2-text-text-muted">
                    {desktop.t("providers.protocolLabel")}
                  </span>
                  <div class="flex items-center rounded-lg border border-v2-border-border-muted bg-v2-background-bg-base p-0.5 text-11-medium">
                    {(["openai", "anthropic"] as const).map((proto) => (
                      <button
                        type="button"
                        class="flex-1 rounded-md py-1"
                        classList={{
                          "bg-v2-text-text-base text-v2-background-bg-base": form().apiType === proto,
                          "text-v2-text-text-muted hover:text-v2-text-text-base": form().apiType !== proto,
                        }}
                        onClick={() => setKeyForm((prev) => (prev ? { ...prev, apiType: proto } : prev))}
                      >
                        {proto === "openai" ? "OpenAI" : "Anthropic"}
                      </button>
                    ))}
                  </div>
                </label>

                <label class="flex flex-col gap-1">
                  <span class="text-[10.5px] font-medium text-v2-text-text-muted">
                    {desktop.t("providers.accountLabel")}
                  </span>
                  <input
                    type="text"
                    class="rounded-lg border border-v2-border-border-muted bg-v2-background-bg-base px-2.5 py-1.5 text-12-regular outline-none placeholder:text-v2-text-text-faint focus:border-v2-border-border-strong"
                    placeholder={desktop.t("providers.accountPlaceholder")}
                    value={form().label}
                    onInput={(e) => setKeyForm((prev) => (prev ? { ...prev, label: e.currentTarget.value } : prev))}
                  />
                </label>

                <label class="flex flex-col gap-1 sm:col-span-2">
                  <span class="text-[10.5px] font-medium text-v2-text-text-muted">
                    {desktop.t("providers.customModelsLabel")}
                  </span>
                  <input
                    type="text"
                    class="rounded-lg border border-v2-border-border-muted bg-v2-background-bg-base px-2.5 py-1.5 font-mono text-12-regular outline-none placeholder:text-v2-text-text-faint focus:border-v2-border-border-strong"
                    placeholder="gpt-5, deepseek-chat, claude-sonnet-4-5"
                    value={form().customModels}
                    onInput={(e) =>
                      setKeyForm((prev) => (prev ? { ...prev, customModels: e.currentTarget.value } : prev))
                    }
                  />
                </label>
              </div>
            </Show>

            <div class="flex items-center justify-end gap-2 pt-1">
              <button
                type="button"
                class="miao-press rounded-lg border border-v2-border-border-muted px-3 py-1.5 text-11-medium text-v2-text-text-muted hover:bg-v2-background-bg-layer-01"
                onClick={() => setKeyForm(undefined)}
              >
                {desktop.t("providers.cancel")}
              </button>
              <button
                type="submit"
                disabled={saving() || reloading()}
                class="miao-press rounded-lg miao-accent-bg px-3.5 py-1.5 text-11-medium text-white hover:opacity-90 disabled:opacity-40"
              >
                {saving() || reloading() ? desktop.t("providers.saving") : desktop.t("providers.saveAndApply")}
              </button>
            </div>
          </form>
        )}
      </Show>

      {/* Unified Search Bar for Providers & Models */}
      <div class="flex items-center gap-2">
        <div class="flex min-w-0 flex-1 items-center gap-2 rounded-xl border border-v2-border-border-muted/80 bg-v2-background-bg-deep/60 px-3 py-2 focus-within:border-v2-border-border-strong">
          <SearchIcon class="size-3.5 shrink-0 text-v2-text-text-faint" />
          <input
            type="text"
            class="min-w-0 flex-1 bg-transparent text-12-regular outline-none placeholder:text-v2-text-text-faint"
            placeholder={desktop.t("providers.searchPlaceholder")}
            value={query()}
            onInput={(event) => setQuery(event.currentTarget.value)}
          />
          <Show when={query().trim()}>
            <button
              type="button"
              class="text-v2-text-text-faint hover:text-v2-text-text-base"
              onClick={() => setQuery("")}
            >
              <XIcon class="size-3.5" />
            </button>
          </Show>
        </div>
        <button
          type="button"
          class="miao-press inline-flex shrink-0 items-center gap-1.5 rounded-xl border border-v2-border-border-muted px-3 py-2 text-11-medium text-v2-text-text-base hover:bg-v2-background-bg-layer-01"
          onClick={openCustomForm}
        >
          <PlusIcon class="size-3.5 miao-accent-text" />
          <span>{desktop.t("providers.addCustom")}</span>
        </button>
      </div>

      {/* Live Model Search Matches when typing a query */}
      <Show when={matchedModels().length > 0}>
        <div class="flex flex-col gap-1.5">
          <div class="flex items-center gap-1.5">
            <SparklesIcon class="size-3 miao-accent-text" />
            <span class="miao-kicker text-v2-text-text-faint">
              {desktop.t("providers.matchedModels")} ({matchedModels().length})
            </span>
          </div>
          <div class="flex flex-col gap-1">
            <For each={matchedModels()}>
              {(row) => {
                const value = () => props.rowValue(row)
                const active = () => value() === props.currentModelValue
                return (
                  <button
                    type="button"
                    class="miao-press flex w-full items-center justify-between gap-2 rounded-xl border border-v2-border-border-muted/70 px-3 py-2 text-left hover:bg-v2-background-bg-layer-01"
                    classList={{ "bg-v2-background-bg-layer-01/80": active() }}
                    onClick={() => props.onSelectModel?.(value())}
                  >
                    <div class="flex min-w-0 items-center gap-2">
                      <ProviderIcon
                        provider={extractRowProvider(row)}
                        model={String(row.model ?? row.model_key ?? "")}
                        class="size-3.5 shrink-0 text-v2-text-text-muted"
                      />
                      <span class="truncate text-12-medium text-v2-text-text-base">
                        {String(row.model ?? row.model_key ?? "")}
                      </span>
                      <span class="shrink-0 rounded border border-v2-border-border-muted/80 bg-v2-background-bg-deep px-1.5 py-0.5 font-mono text-[10px] text-v2-text-text-muted">
                        {extractRowProvider(row)}
                      </span>
                    </div>
                    <Show
                      when={active()}
                      fallback={
                        <span class="shrink-0 text-[10.5px] font-medium text-v2-text-text-faint">
                          {desktop.t("providers.useModel")}
                        </span>
                      }
                    >
                      <CheckCircleIcon class="size-3.5 shrink-0 miao-accent-text" />
                    </Show>
                  </button>
                )
              }}
            </For>
          </div>
        </div>
      </Show>

      {/* Connected Providers */}
      <Show when={connectedProviders().length > 0}>
        <div class="flex flex-col gap-1.5">
          <span class="miao-kicker text-v2-text-text-faint">
            {desktop.t("providers.connectedSection")} ({connectedProviders().length})
          </span>
          <div class="flex flex-col gap-1.5">
            <For each={connectedProviders()}>
              {(item) => {
                const creds = () => credentialsByIntegration().get(item.id) ?? []
                const custom = () => customByIntegration().get(item.id)
                const hasOAuth = () => creds().some((c) => c.kind === "oauth")
                const hasKey = () => creds().some((c) => c.kind === "key")
                const confirming = () => confirmRemoveId() === item.id
                return (
                  <div class="flex flex-col gap-2 rounded-xl border border-v2-border-border-muted/80 bg-v2-background-bg-deep/45 px-3.5 py-2.5">
                    <div class="flex items-center justify-between gap-3">
                      <div class="flex min-w-0 flex-1 items-center gap-2.5">
                        <span class="flex size-7 shrink-0 items-center justify-center rounded-lg border border-v2-border-border-muted/70 bg-v2-background-bg-base text-v2-text-text-base">
                          <ProviderIcon provider={item.id} class="size-3.5 miao-accent-text" />
                        </span>
                        <div class="min-w-0 flex-1">
                          <div class="flex flex-wrap items-center gap-1.5">
                            <span class="truncate text-12-medium text-v2-text-text-base">{item.name}</span>
                          <span class="font-mono text-[10px] text-v2-text-text-faint">{item.id}</span>
                          <Show when={hasOAuth()}>
                            <span class="miao-accent-pill rounded-full px-1.5 py-0.2 text-[9.5px] font-medium">
                              OAuth
                            </span>
                          </Show>
                          <Show when={hasKey()}>
                            <span class="rounded-full border border-v2-border-border-muted px-1.5 py-0.2 text-[9.5px] font-medium text-v2-text-text-muted">
                              API Key
                            </span>
                          </Show>
                          <Show when={!hasOAuth() && !hasKey()}>
                            <span class="rounded-full border border-v2-border-border-muted px-1.5 py-0.2 text-[9.5px] text-v2-text-text-faint">
                              Env / Config
                            </span>
                          </Show>
                        </div>
                        <div class="mt-0.5 flex flex-wrap items-center gap-2 font-mono text-[10px] text-v2-text-text-faint">
                          <Show when={item.models > 0}>
                            <span>{desktop.t("providers.modelCount", { count: item.models })}</span>
                          </Show>
                          <Show when={custom()?.base_url}>
                            <span class="truncate">{custom()!.base_url}</span>
                          </Show>
                        </div>
                        </div>
                      </div>

                      <div class="flex shrink-0 items-center gap-1.5">
                        <Show when={item.id === "openai" || item.id === "github-copilot"}>
                          <button
                            type="button"
                            class="miao-press rounded-lg border border-v2-border-border-muted px-2 py-1 text-[10.5px] font-medium text-v2-text-text-base hover:bg-v2-background-bg-layer-01"
                            onClick={() => void startOAuth(item.id as "openai" | "github-copilot")}
                          >
                            OAuth
                          </button>
                        </Show>
                        <button
                          type="button"
                          class="miao-press rounded-lg border border-v2-border-border-muted px-2 py-1 text-[10.5px] font-medium text-v2-text-text-base hover:bg-v2-background-bg-layer-01"
                          onClick={() => openPresetKeyForm(item.id, item.name)}
                        >
                          {desktop.t("providers.updateKey")}
                        </button>
                        <Show when={creds().length > 0}>
                          <Show
                            when={confirming()}
                            fallback={
                              <button
                                type="button"
                                class="miao-press inline-flex size-7 items-center justify-center rounded-lg text-v2-text-text-faint hover:bg-v2-background-bg-layer-01 hover:text-v2-text-text-base"
                                title={desktop.t("providers.disconnect")}
                                onClick={() => setConfirmRemoveId(item.id)}
                              >
                                <TrashIcon class="size-3.5" />
                              </button>
                            }
                          >
                            <button
                              type="button"
                              disabled={saving() || reloading()}
                              class="miao-press rounded-lg border border-v2-border-border-muted px-2 py-1 text-[10.5px] font-medium miao-rust-text hover:bg-v2-background-bg-layer-01"
                              onClick={() => void removeCredential(item.id)}
                            >
                              {desktop.t("providers.confirmDisconnect")}
                            </button>
                          </Show>
                        </Show>
                      </div>
                    </div>
                  </div>
                )
              }}
            </For>
          </div>
        </div>
      </Show>

      {/* Available Providers Directory */}
      <div class="flex flex-col gap-1.5">
        <div class="flex items-center justify-between">
          <span class="miao-kicker text-v2-text-text-faint">
            {desktop.t("providers.availableSection")} ({availableProviders().length})
          </span>
          <Show when={props.onOpenConfigDir}>
            <button
              type="button"
              class="inline-flex items-center gap-1 text-[10.5px] text-v2-text-text-faint hover:text-v2-text-text-base"
              onClick={props.onOpenConfigDir}
            >
              <ExternalLinkIcon class="size-3" />
              <span>miao.json</span>
            </button>
          </Show>
        </div>

        <Show
          when={availableProviders().length > 0}
          fallback={
            <div class="rounded-xl border border-dashed border-v2-border-border-muted px-4 py-6 text-center text-11-regular text-v2-text-text-faint">
              {desktop.t("providers.emptySearch")}
            </div>
          }
        >
          <div class="flex flex-col gap-1">
            <For each={availableProviders()}>
              {(item) => (
                <div class="flex items-center justify-between gap-3 rounded-xl border border-v2-border-border-muted/65 px-3.5 py-2.5 transition-colors hover:bg-v2-background-bg-layer-01/60">
                  <div class="flex min-w-0 flex-1 items-center gap-2.5">
                    <span class="flex size-7 shrink-0 items-center justify-center rounded-lg border border-v2-border-border-muted/60 bg-v2-background-bg-deep text-v2-text-text-muted">
                      <ProviderIcon provider={item.id} class="size-3.5" />
                    </span>
                    <div class="min-w-0 flex-1">
                      <div class="flex items-center gap-2">
                        <span class="truncate text-12-medium text-v2-text-text-base">{item.name}</span>
                      <span class="font-mono text-[10px] text-v2-text-text-faint">{item.id}</span>
                      <Show when={item.models > 0}>
                        <span class="rounded bg-v2-background-bg-deep px-1.5 py-0.2 font-mono text-[9.5px] text-v2-text-text-faint">
                          {item.models}
                        </span>
                      </Show>
                    </div>
                    <Show when={item.preset}>
                      {(preset) => (
                        <div class="mt-0.5 truncate text-[10.5px] text-v2-text-text-faint">
                          {desktop.isZh() ? preset().hintZh : preset().hintEn}
                        </div>
                      )}
                    </Show>
                    </div>
                  </div>

                  <div class="flex shrink-0 items-center gap-1.5">
                    <Show when={item.id === "openai" || item.id === "github-copilot"}>
                      <button
                        type="button"
                        class="miao-press rounded-lg miao-accent-bg px-2.5 py-1 text-[11px] font-medium text-white hover:opacity-90"
                        onClick={() => void startOAuth(item.id as "openai" | "github-copilot")}
                      >
                        OAuth
                      </button>
                    </Show>
                    <button
                      type="button"
                      class="miao-press rounded-lg border border-v2-border-border-muted bg-v2-background-bg-base px-2.5 py-1 text-[11px] font-medium text-v2-text-text-base hover:bg-v2-background-bg-layer-01"
                      onClick={() => openPresetKeyForm(item.id, item.name)}
                    >
                      API Key
                    </button>
                  </div>
                </div>
              )}
            </For>
          </div>
        </Show>
      </div>

      {/* Device Code OAuth Overlay Modal */}
      <Show when={oauth()}>
        {(flow) => (
          <div
            class="miao-backdrop-enter fixed inset-0 z-[60] flex items-center justify-center bg-black/50 p-4 backdrop-blur-[4px]"
            onClick={closeOAuth}
          >
            <div
              class="miao-modal-enter miao-modal-card flex w-[420px] max-w-full flex-col gap-4 rounded-2xl border border-v2-border-border-muted bg-v2-background-bg-base p-5"
              onClick={(event) => event.stopPropagation()}
            >
              <div class="flex items-center justify-between gap-2">
                <div class="flex items-center gap-2">
                  <span class="miao-accent-pill flex size-7 items-center justify-center rounded-lg">
                    <ProviderIcon provider={flow().provider} class="size-4" />
                  </span>
                  <div>
                    <div class="text-13-medium text-v2-text-text-base">{flow().title}</div>
                    <div class="text-[10.5px] text-v2-text-text-faint">{desktop.t("providers.oauthDeviceSubtitle")}</div>
                  </div>
                </div>
                <button
                  type="button"
                  class="inline-flex size-7 items-center justify-center rounded-lg text-v2-text-text-faint hover:bg-v2-background-bg-layer-01 hover:text-v2-text-text-base"
                  onClick={closeOAuth}
                >
                  <XIcon class="size-4" />
                </button>
              </div>

              <Show when={flow().starting}>
                <div class="flex items-center justify-center gap-2.5 py-8 text-12-regular text-v2-text-text-muted">
                  <span class="size-2 animate-pulse rounded-full miao-accent-bg" />
                  <span>{desktop.t("providers.oauthStarting")}</span>
                </div>
              </Show>

              <Show when={flow().error}>
                {(err) => (
                  <div class="miao-rust-surface flex items-start gap-2 rounded-xl border p-3 text-11-regular">
                    <AlertCircleIcon class="mt-0.5 size-4 shrink-0" />
                    <span class="break-words">{err()}</span>
                  </div>
                )}
              </Show>

              <Show when={flow().session}>
                {(session) => (
                  <>
                    <div class="flex flex-col items-center gap-2 rounded-xl border border-v2-border-border-muted bg-v2-background-bg-deep px-4 py-4 text-center">
                      <span class="miao-kicker text-v2-text-text-faint">{desktop.t("providers.oauthCodeLabel")}</span>
                      <div class="select-all font-mono text-[24px] font-semibold tracking-[0.22em] text-v2-text-text-base">
                        {session().user_code}
                      </div>
                      <button
                        type="button"
                        class="miao-press mt-1 inline-flex items-center gap-1.5 rounded-lg border border-v2-border-border-muted bg-v2-background-bg-base px-3 py-1 text-11-medium text-v2-text-text-base hover:bg-v2-background-bg-layer-01"
                        onClick={copyOAuthCode}
                      >
                        <CopyIcon class="size-3.5" />
                        <span>{flow().copied ? desktop.t("providers.copied") : desktop.t("providers.copyCode")}</span>
                      </button>
                    </div>

                    <button
                      type="button"
                      class="miao-press inline-flex w-full items-center justify-center gap-2 rounded-xl miao-accent-bg px-4 py-2.5 text-12-medium text-white hover:opacity-90"
                      onClick={() => void props.bridge.openExternalUrl(session().verification_url)}
                    >
                      <ExternalLinkIcon class="size-3.5" />
                      <span>{desktop.t("providers.openBrowser")}</span>
                    </button>

                    <Show when={!flow().error}>
                      <div class="flex items-center justify-center gap-2 text-11-regular text-v2-text-text-faint">
                        <span class="size-2 animate-pulse rounded-full miao-accent-bg" />
                        <span>{flow().statusText ?? desktop.t("providers.oauthWaiting")}</span>
                      </div>
                    </Show>
                  </>
                )}
              </Show>

              <div class="flex items-center justify-end gap-2 border-t border-v2-border-border-muted/60 pt-3">
                <Show when={flow().error}>
                  <button
                    type="button"
                    class="miao-press rounded-lg miao-accent-bg px-3 py-1.5 text-11-medium text-white hover:opacity-90"
                    onClick={() => void startOAuth(flow().provider)}
                  >
                    {desktop.t("providers.retry")}
                  </button>
                </Show>
                <button
                  type="button"
                  class="miao-press rounded-lg border border-v2-border-border-muted px-3 py-1.5 text-11-medium text-v2-text-text-muted hover:bg-v2-background-bg-layer-01"
                  onClick={closeOAuth}
                >
                  {desktop.t("providers.cancel")}
                </button>
              </div>
            </div>
          </div>
        )}
      </Show>
    </div>
  )
}

export function ProvidersModal(props: {
  open: boolean
  onClose: () => void
  bridge: ProviderBridge
  providerCatalog: EngineProviderCatalogRow[]
  models: EngineModelRow[]
  currentModelValue: string
  rowValue: (row: EngineModelRow) => string
  onSelectModel?: (value: string) => void
  onRefreshCatalog?: () => Promise<void>
  onOpenConfigDir?: () => void
  onWalletChange?: (wallet: MiaoAccountStatus | undefined) => void
}) {
  const desktop = useDesktopText()

  createEffect(() => {
    if (!props.open) return
    const handler = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        event.preventDefault()
        props.onClose()
      }
    }
    window.addEventListener("keydown", handler)
    onCleanup(() => window.removeEventListener("keydown", handler))
  })

  return (
    <Show when={props.open}>
      <div
        class="miao-backdrop-enter fixed inset-0 z-50 flex items-center justify-center bg-black/40 p-4 backdrop-blur-[4px]"
        onClick={props.onClose}
      >
        <div
          class="miao-modal-enter miao-modal-card flex h-[620px] max-h-[88vh] w-[660px] max-w-full flex-col overflow-hidden rounded-2xl border border-v2-border-border-muted bg-v2-background-bg-base"
          onClick={(event) => event.stopPropagation()}
        >
          <div class="flex h-13 shrink-0 items-center justify-between border-b border-v2-border-border-muted/60 px-5">
            <div class="flex items-center gap-2.5">
              <span class="miao-accent-pill flex size-7 items-center justify-center rounded-lg">
                <KeyIcon class="size-3.5" />
              </span>
              <div>
                <h2 class="text-14-medium leading-tight tracking-tight text-v2-text-text-base">
                  {desktop.t("providers.title")}
                </h2>
                <p class="text-[10.5px] text-v2-text-text-faint">{desktop.t("providers.subtitle")}</p>
              </div>
            </div>
            <button
              type="button"
              class="miao-press inline-flex size-7 items-center justify-center rounded-lg text-v2-text-text-faint hover:bg-v2-background-bg-layer-01 hover:text-v2-text-text-base"
              onClick={props.onClose}
            >
              <XIcon class="size-4" />
            </button>
          </div>
          <div class="min-h-0 flex-1 overflow-y-auto px-5 py-4">
            <ProvidersPanel
              active={props.open}
              bridge={props.bridge}
              providerCatalog={props.providerCatalog}
              models={props.models}
              currentModelValue={props.currentModelValue}
              rowValue={props.rowValue}
              onSelectModel={(val) => {
                props.onSelectModel?.(val)
                props.onClose()
              }}
              onRefreshCatalog={props.onRefreshCatalog}
              onOpenConfigDir={props.onOpenConfigDir}
              onWalletChange={props.onWalletChange}
            />
          </div>
        </div>
      </div>
    </Show>
  )
}

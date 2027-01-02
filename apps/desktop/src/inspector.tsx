import type {
  EngineAcpPlanQuota,
  EngineChildSession,
  EngineExternalSyncStatus,
  EngineHourlyUsage,
  EnginePlanQuota,
  EnginePrCloseResponse,
  EnginePrCommentResponse,
  EnginePrCreateResponse,
  EnginePrDetailResponse,
  EnginePrListResponse,
  EnginePrMergeResponse,
  EnginePrSummary,
  EngineRepoAccountsResponse,
  EngineSessionStateDocument,
  EngineTodoItem,
  EngineVcsDiff,
  EngineVcsStatus,
} from "@miao/app"
import { For, Show, createMemo, createSignal, onCleanup } from "solid-js"
import {
  formatAcpQuotaBucketLabel,
  formatAcpQuotaReset,
  summarizeAcpSessionUsage,
  type AcpExternalSession,
} from "./acp-sessions"
import {
  buildCreatorModePrompt,
  buildSandboxedWidgetSrcDoc,
  builtinStarterWidgets,
  loadCreatorWidgets,
  parseWidgetManifestJson,
  removeCreatorWidget,
  saveCreatorWidgets,
  upsertCreatorWidget,
  type CreatorWidget,
} from "./creator-widgets"
import { detectPreviewKind } from "./doc-preview"
import {
  buildDiscardFileCommand,
  buildEditInMttyCommand,
  buildOpenInMttyCommand,
  filterFilesByScope,
  formatDiffReviewPrompt,
  parseUnifiedDiffLines,
  type DiffReviewComment,
  type DiffScope,
  type ParsedDiffLine,
} from "./diff-review"
import type { SessionArtifact, SessionContextUsage } from "./events"
import {
  buildFetchPrFeedbackCommand,
  buildGitCommitCommand,
  defaultPrDraft,
  extractPrUrl,
  formatPrFeedbackPrompt,
  formatPrReviewGuidePrompt,
  formatRepoAccountBadge,
  parsePrFeedback,
  prDetailToFeedback,
  type PrFeedback,
} from "./git-workflow"
import { buildGoalResumePrompt, deriveSessionGoalState } from "./goal-resume"
import { buildSubagentCards, type SubagentCardItem } from "./subagent-panel"
import { buildCrossAgentSavingsSummary } from "./cross-agent-savings"
import { buildOrchestratorPrompt, buildSynthesizeWorkersPrompt, summarizeWorkerTree } from "./orchestrator"
import { useDesktopText } from "./i18n"
import {
  countOpenTodos,
  extractSessionTodos,
  formatQuotaAmount,
  formatQuotaProviderTitle,
  normalizeProviderId,
  resolveProviderMeters,
} from "./inspector-usage"
import type { MiaoAccountStatus } from "./providers-modal"
import { getMiaoPricingWindow, summarizeMiaoWallet } from "./wallet"
import { buildSavingsCardSvg, renderSavingsCardPngBlob, svgToDataUrl } from "./savings-card"
import { analyzeContextCompiler } from "./context-compiler"
import {
  evaluateBudgetStatus,
  loadSessionBudgetGuard,
  saveSessionBudgetGuard,
  type SessionBudgetGuard,
} from "./budget-guard"
import {
  VERIFY_PRESETS,
  buildVerifyFixPrompt,
  loadWorkspaceVerifyCommand,
  saveWorkspaceVerifyCommand,
  trimVerifyOutput,
} from "./verify-loop"
import {
  AlertCircleIcon,
  ArrowDownLeftIcon,
  ArrowUpRightIcon,
  BarChartIcon,
  BrainIcon,
  CheckCircleIcon,
  ClockIcon,
  CoinsIcon,
  CpuIcon,
  DiffIcon,
  ExternalLinkIcon,
  FileCodeIcon,
  GaugeIcon,
  GitBranchIcon,
  LayersIcon,
  ListChecksIcon,
  ProviderIcon,
  RefreshIcon,
  RepeatIcon,
  SendIcon,
  SparklesIcon,
  StopIcon,
  TargetIcon,
  TerminalIcon,
  WalletIcon,
  WrenchIcon,
  XIcon,
  ZapIcon,
} from "./icons"

export type InspectorTab = "usage" | "plan" | "changes" | "activity"

export type ShellExecutionResult = {
  output: string
  exitCode?: number
  durationMs?: number
}

export type InspectorProps = {
  open: boolean
  tab: InspectorTab
  onTabChange: (tab: InspectorTab) => void
  onClose: () => void
  sessionState: EngineSessionStateDocument | undefined
  vcsStatus: EngineVcsStatus | undefined
  vcsLoading: boolean
  selectedDiffPath: string | undefined
  selectedDiff: EngineVcsDiff | undefined
  diffLoading: boolean
  onSelectDiffPath: (path: string) => void
  onRefreshVcs: () => void
  artifacts: SessionArtifact[]
  jobs: { jobs?: Array<Record<string, unknown>>; subagents?: Array<Record<string, unknown>> } | undefined
  childSessions?: EngineChildSession[]
  onOpenChildSession?: (sessionId: string) => void
  onFollowUpChild?: (sessionId: string, prompt: string) => Promise<void> | void
  onCancelChild?: (sessionId: string) => Promise<void> | void
  usage: Record<string, unknown> | undefined
  hourlyUsage: EngineHourlyUsage | undefined
  quota: EnginePlanQuota | undefined
  activeProvider?: string
  contextUsage: SessionContextUsage | undefined
  onRefreshUsage: () => void
  onOpenConfigDir: () => void
  onRunShell: (command: string) => Promise<ShellExecutionResult>
  onCancelJob?: (jobID: string) => Promise<void> | void
  onStopAllJobs?: () => Promise<void> | void
  onOpenPath: (path: string) => void
  onPreviewPath?: (path: string) => void
  onLoadWorkspaceWidgets?: (workspace: string) => Promise<string[]>
  onSendPrompt?: (prompt: string) => Promise<void> | void
  latestTurnPaths?: ReadonlySet<string>
  workspace?: string
  miaoWallet?: MiaoAccountStatus
  miaoWalletBusy?: boolean
  onSyncMiaoWallet?: () => Promise<void> | void
  onLoginMiaoGithub?: () => Promise<void> | void
  onOpenProviders?: () => void
  hasActiveSession?: boolean
  onCompactSession?: () => void
  onOpenModelPicker?: () => void
  onOpenExternal?: (url: string) => void
  onFetchPrDetail?: (number?: number) => Promise<EnginePrDetailResponse | undefined>
  onFetchPrList?: () => Promise<EnginePrListResponse | undefined>
  onFetchRepoAccounts?: () => Promise<EngineRepoAccountsResponse | undefined>
  onCreatePr?: (input: {
    title: string
    head: string
    base: string
    body?: string
  }) => Promise<EnginePrCreateResponse | undefined>
  onCommentPr?: (number: number, body: string) => Promise<EnginePrCommentResponse | undefined>
  onMergePr?: (number: number, method: "merge" | "squash" | "rebase") => Promise<EnginePrMergeResponse | undefined>
  onClosePr?: (number: number) => Promise<EnginePrCloseResponse | undefined>
  onOpenDeliveryProof?: () => void
  onExternalSyncStatus?: () => Promise<EngineExternalSyncStatus>
  onOpenExternalSyncSettings?: () => void
  acpSession?: AcpExternalSession
  acpModelLabel?: string
  acpThoughtLabel?: string
  acpTier?: string
  acpPlanQuota?: EngineAcpPlanQuota
  acpQuotaLoading?: boolean
  acpProbing?: boolean
  onOpenAcpModelPicker?: () => void
  onRefreshAcpProbe?: () => void
  onRefreshAcpQuota?: () => void
}

const QUICK_SCRIPTS = ["git status", "git diff --stat", "bun test", "bun typecheck", "bun run build"] as const

function isJobActive(job: Record<string, unknown>): boolean {
  const state = String(job.state ?? job.status ?? "").toLowerCase()
  if (!state) return true
  return !["completed", "done", "failed", "cancelled", "canceled", "stopped", "exited", "idle"].includes(state)
}

function compactTokens(tokens: number): string {
  if (!Number.isFinite(tokens) || tokens <= 0) return "0"
  if (tokens < 1_000) return String(Math.round(tokens))
  if (tokens < 1_000_000) return `${(tokens / 1_000).toFixed(1)}k`
  return `${(tokens / 1_000_000).toFixed(2)}m`
}

function formatMoney(amount: number, currency = "USD"): string {
  const cur = currency.trim().toUpperCase()
  const sym = cur === "CNY" || cur === "RMB" ? "¥" : cur === "EUR" ? "€" : cur === "USD" || !cur ? "$" : `${cur} `
  if (amount === 0) return `${sym}0.00`
  if (amount < 0.01) return `${sym}${amount.toFixed(4)}`
  if (amount < 1) return `${sym}${amount.toFixed(3)}`
  return `${sym}${amount.toFixed(2)}`
}

function formatResetCountdown(resetAtMs: number | null | undefined, isZh: boolean): string | undefined {
  if (typeof resetAtMs !== "number" || !Number.isFinite(resetAtMs)) return undefined
  const leftSec = Math.max(0, Math.floor((resetAtMs - Date.now()) / 1000))
  if (leftSec === 0) return isZh ? "即将重置" : "Resets now"
  if (leftSec < 60) return isZh ? `${leftSec}s 后重置` : `Resets in ${leftSec}s`
  if (leftSec < 3600) {
    const mins = Math.floor(leftSec / 60)
    return isZh ? `${mins}m 后重置` : `Resets in ${mins}m`
  }
  if (leftSec < 86400) {
    const hrs = Math.floor(leftSec / 3600)
    const mins = Math.floor((leftSec % 3600) / 60)
    return isZh ? `${hrs}h${mins}m 后重置` : `Resets in ${hrs}h${mins}m`
  }
  const days = Math.floor(leftSec / 86400)
  return isZh ? `${days}d 后重置` : `Resets in ${days}d`
}

function statusBadge(file: { kind?: string; index?: string; worktree?: string }) {
  if (file.kind === "untracked") return { label: "U", tone: "miao-accent-pill" }
  if (file.kind === "conflicted") return { label: "!", tone: "miao-rust-pill" }
  const code = (file.worktree && file.worktree !== "." ? file.worktree : file.index) || "M"
  if (code === "A") return { label: "A", tone: "miao-accent-pill" }
  if (code === "D") return { label: "D", tone: "bg-v2-text-text-base text-v2-background-bg-base" }
  if (code === "R") return { label: "R", tone: "bg-v2-background-bg-layer-01 text-v2-text-text-muted" }
  return { label: "M", tone: "bg-v2-background-bg-layer-02 text-v2-text-text-base" }
}

function todoIcon(status: EngineTodoItem["status"]) {
  if (status === "completed") return <CheckCircleIcon class="size-3.5 shrink-0 miao-accent-text" />
  if (status === "in_progress") return <span class="mt-1 block size-2.5 shrink-0 animate-pulse rounded-full miao-accent-bg" />
  if (status === "blocked") return <AlertCircleIcon class="size-3.5 shrink-0 miao-rust-text" />
  return <ClockIcon class="size-3.5 shrink-0 text-v2-text-text-faint" />
}

function resolveFilePath(workspace: string | undefined, relative: string): string {
  if (!workspace) return relative
  if (relative.startsWith("/") || /^[A-Za-z]:[\\/]/.test(relative)) return relative
  const sep = workspace.includes("\\") ? "\\" : "/"
  return `${workspace.replace(/[\\/]+$/, "")}${sep}${relative}`
}

function UnifiedDiffView(props: {
  path: string
  diff: string
  comments: DiffReviewComment[]
  onAddComment: (comment: Omit<DiffReviewComment, "id">) => void
  onSendImmediateComment?: (comment: Omit<DiffReviewComment, "id">) => void
  onRemoveComment: (id: string) => void
}) {
  const desktop = useDesktopText()
  const lines = createMemo(() => parseUnifiedDiffLines(props.diff))
  const [draftTarget, setDraftTarget] = createSignal<{ index: number; line: number; side: "new" | "old"; snippet: string } | undefined>()
  const [draftText, setDraftText] = createSignal("")

  const commentsForLine = (lineNum: number | undefined, side: "new" | "old") => {
    if (lineNum === undefined) return []
    return props.comments.filter((c) => c.path === props.path && c.line === lineNum && c.side === side)
  }

  const openDraft = (entry: ParsedDiffLine) => {
    if (!entry.commentable) return
    const side: "new" | "old" = entry.kind === "removed" ? "old" : "new"
    const lineNum = side === "old" ? entry.oldLine : (entry.newLine ?? entry.oldLine)
    if (lineNum === undefined) return
    setDraftTarget({ index: entry.index, line: lineNum, side, snippet: entry.raw })
    setDraftText("")
  }

  const commitDraft = (sendImmediately = false) => {
    const target = draftTarget()
    const body = draftText().trim()
    if (!target || !body) return
    const payload = {
      path: props.path,
      line: target.line,
      side: target.side,
      snippet: target.snippet,
      comment: body,
    }
    setDraftTarget(undefined)
    setDraftText("")
    if (sendImmediately && props.onSendImmediateComment) {
      props.onSendImmediateComment(payload)
      return
    }
    props.onAddComment(payload)
  }

  return (
    <div class="overflow-x-auto rounded-xl border border-v2-border-border-muted bg-v2-background-bg-deep p-2 font-mono text-[11px] leading-[1.55]">
      <For each={lines()}>
        {(entry) => {
          const lineNum = () => (entry.kind === "removed" ? entry.oldLine : (entry.newLine ?? entry.oldLine))
          const side = (): "new" | "old" => (entry.kind === "removed" ? "old" : "new")
          const inlineComments = () => commentsForLine(lineNum(), side())
          const isDrafting = () => draftTarget()?.index === entry.index
          return (
            <div>
              <div
                class="group/diff flex items-start gap-1.5 px-1"
                classList={{
                  "miao-accent-pill": entry.kind === "added",
                  "bg-v2-background-bg-layer-02 text-v2-text-text-muted": entry.kind === "removed",
                  "bg-v2-background-bg-layer-01 text-v2-text-text-faint font-medium my-0.5": entry.kind === "hunk",
                  "text-v2-text-text-faint": entry.kind === "header",
                  "text-v2-text-text-base": entry.kind === "context",
                }}
              >
                <Show
                  when={entry.commentable}
                  fallback={<span class="w-9 shrink-0 select-none text-right text-[10px] opacity-40" />}
                >
                  <button
                    type="button"
                    class="inline-flex w-9 shrink-0 select-none items-center justify-end gap-0.5 text-right text-[10px] text-v2-text-text-faint hover:text-v2-text-text-base"
                    title={desktop.t("diff.addComment")}
                    onClick={() => openDraft(entry)}
                  >
                    <span class="miao-accent-text opacity-0 font-bold transition-opacity group-hover/diff:opacity-100">+</span>
                    <span>{lineNum()}</span>
                  </button>
                </Show>
                <span class="min-w-0 flex-1 whitespace-pre">{entry.raw || " "}</span>
              </div>
              <For each={inlineComments()}>
                {(item) => (
                  <div class="my-1 ml-10 flex items-start justify-between gap-2 rounded-lg border miao-accent-border bg-v2-background-bg-base px-2.5 py-1.5 font-sans text-[11.5px] text-v2-text-text-base">
                    <span class="min-w-0 flex-1 whitespace-pre-wrap break-words">{item.comment}</span>
                    <button
                      type="button"
                      class="shrink-0 text-v2-text-text-faint hover:text-v2-text-text-base"
                      onClick={() => props.onRemoveComment(item.id)}
                    >
                      ×
                    </button>
                  </div>
                )}
              </For>
              <Show when={isDrafting()}>
                <div class="my-1 ml-10 flex items-center gap-1.5 rounded-lg border border-v2-border-border-strong bg-v2-background-bg-base p-1.5 font-sans">
                  <input
                    type="text"
                    autofocus
                    class="min-w-0 flex-1 bg-transparent px-1.5 py-0.5 text-[11.5px] outline-none placeholder:text-v2-text-text-faint"
                    placeholder={desktop.t("diff.commentPlaceholder")}
                    value={draftText()}
                    onInput={(event) => setDraftText(event.currentTarget.value)}
                    onKeyDown={(event) => {
                      if (event.key === "Enter") {
                        event.preventDefault()
                        commitDraft(event.metaKey || event.ctrlKey)
                      } else if (event.key === "Escape") {
                        event.preventDefault()
                        setDraftTarget(undefined)
                      }
                    }}
                  />
                  <button
                    type="button"
                    disabled={!draftText().trim()}
                    class="miao-press shrink-0 rounded-md border border-v2-border-border-muted bg-v2-background-bg-layer-01 px-2 py-0.5 text-[11px] font-medium text-v2-text-text-base disabled:opacity-35"
                    onClick={() => commitDraft(false)}
                  >
                    {desktop.t("diff.commentAdd")}
                  </button>
                  <Show when={props.onSendImmediateComment}>
                    <button
                      type="button"
                      disabled={!draftText().trim()}
                      class="miao-press shrink-0 rounded-md miao-accent-bg px-2 py-0.5 text-[11px] font-medium text-white disabled:opacity-35"
                      onClick={() => commitDraft(true)}
                    >
                      {desktop.t("diff.commentSendNow")}
                    </button>
                  </Show>
                  <button
                    type="button"
                    class="shrink-0 px-1 text-[11px] text-v2-text-text-faint hover:text-v2-text-text-base"
                    onClick={() => setDraftTarget(undefined)}
                  >
                    ×
                  </button>
                </div>
              </Show>
            </div>
          )
        }}
      </For>
    </div>
  )
}

export function InspectorPanel(props: InspectorProps) {
  const desktop = useDesktopText()
  const [shellInput, setShellInput] = createSignal("")
  const [shellRunning, setShellRunning] = createSignal(false)
  const [shellLog, setShellLog] = createSignal<Array<{ cmd: string; out: string; exitCode?: number; durationMs?: number }>>([])
  const [copiedDiff, setCopiedDiff] = createSignal(false)
  const [commitMessage, setCommitMessage] = createSignal("")
  const [gitBusy, setGitBusy] = createSignal<
    "commit" | "push" | "pr" | "prCheck" | "prComment" | "prMerge" | "prClose" | "discard" | undefined
  >()
  const [gitNotice, setGitNotice] = createSignal<{ ok: boolean; text: string; url?: string } | undefined>()
  const [prFeedback, setPrFeedback] = createSignal<PrFeedback | undefined>()
  const [openPrs, setOpenPrs] = createSignal<EnginePrSummary[]>([])
  const [openPrsLoaded, setOpenPrsLoaded] = createSignal(false)
  const [repoAccounts, setRepoAccounts] = createSignal<EngineRepoAccountsResponse | undefined>()
  const [prCreateOpen, setPrCreateOpen] = createSignal(false)
  const [prDraftTitle, setPrDraftTitle] = createSignal("")
  const [prDraftHead, setPrDraftHead] = createSignal("")
  const [prDraftBase, setPrDraftBase] = createSignal("main")
  const [prDraftBody, setPrDraftBody] = createSignal("")
  const [prCommentText, setPrCommentText] = createSignal("")
  const [prMergeMethod, setPrMergeMethod] = createSignal<"squash" | "merge" | "rebase">("squash")
  const [confirmPrAction, setConfirmPrAction] = createSignal<"merge" | "close" | undefined>()
  const [diffScope, setDiffScope] = createSignal<DiffScope>("all")
  const [reviewComments, setReviewComments] = createSignal<DiffReviewComment[]>([])
  const [confirmDiscardPath, setConfirmDiscardPath] = createSignal<string | undefined>()
  const [subagentDrafts, setSubagentDrafts] = createSignal<Record<string, string>>({})
  const [subagentBusyId, setSubagentBusyId] = createSignal<string>()
  const [externalSync, setExternalSync] = createSignal<EngineExternalSyncStatus | undefined>()
  const [externalSyncLoaded, setExternalSyncLoaded] = createSignal(false)
  const [orchestratorOpen, setOrchestratorOpen] = createSignal(false)
  const [orchestratorGoal, setOrchestratorGoal] = createSignal("")
  const [orchestratorWorkers, setOrchestratorWorkers] = createSignal<2 | 3>(2)

  const subagentCards = createMemo(() => buildSubagentCards(props.childSessions, props.jobs?.subagents))
  const workerTreeSummary = createMemo(() => summarizeWorkerTree(subagentCards()))

  const loadExternalSyncSummary = () => {
    if (!props.onExternalSyncStatus || externalSyncLoaded()) return
    setExternalSyncLoaded(true)
    void props
      .onExternalSyncStatus()
      .then((res) => setExternalSync(res))
      .catch(() => {})
  }

  const submitOrchestratorPlan = async () => {
    const prompt = buildOrchestratorPrompt(orchestratorGoal(), orchestratorWorkers(), desktop.isZh())
    if (!prompt || !props.onSendPrompt) return
    setOrchestratorGoal("")
    setOrchestratorOpen(false)
    await props.onSendPrompt(prompt)
  }

  const submitSynthesizeWorkers = async () => {
    const prompt = buildSynthesizeWorkersPrompt(subagentCards(), desktop.isZh())
    if (!prompt || !props.onSendPrompt) return
    await props.onSendPrompt(prompt)
  }

  const sendSubagentFollowUp = async (card: SubagentCardItem) => {
    const prompt = (subagentDrafts()[card.sessionId] ?? "").trim()
    if (!prompt || !props.onFollowUpChild || subagentBusyId()) return
    setSubagentBusyId(card.sessionId)
    try {
      await props.onFollowUpChild(card.sessionId, prompt)
      setSubagentDrafts((prev) => ({ ...prev, [card.sessionId]: "" }))
    } finally {
      setSubagentBusyId(undefined)
    }
  }

  const [creatorWidgets, setCreatorWidgets] = createSignal<CreatorWidget[]>(loadCreatorWidgets())
  const [creatorDraft, setCreatorDraft] = createSignal("")
  const [creatorScanning, setCreatorScanning] = createSignal(false)

  const mountWidget = (widget: CreatorWidget) => {
    const next = upsertCreatorWidget(creatorWidgets(), widget)
    setCreatorWidgets(next)
    saveCreatorWidgets(next)
  }

  const unmountWidget = (id: string) => {
    const next = removeCreatorWidget(creatorWidgets(), id)
    setCreatorWidgets(next)
    saveCreatorWidgets(next)
  }

  const scanWorkspaceWidgets = async () => {
    if (!props.workspace || !props.onLoadWorkspaceWidgets || creatorScanning()) return
    setCreatorScanning(true)
    try {
      const manifests = await props.onLoadWorkspaceWidgets(props.workspace)
      let next = creatorWidgets()
      for (const raw of manifests) {
        const parsed = parseWidgetManifestJson(raw)
        if (parsed) next = upsertCreatorWidget(next, parsed)
      }
      setCreatorWidgets(next)
      saveCreatorWidgets(next)
    } finally {
      setCreatorScanning(false)
    }
  }

  const isDarkSurface = () =>
    typeof document !== "undefined" &&
    (document.documentElement.classList.contains("dark") ||
      document.documentElement.getAttribute("data-theme") === "dark")

  const addReviewComment = (input: Omit<DiffReviewComment, "id">) => {
    const id = `rc_${Date.now().toString(36)}_${Math.random().toString(36).slice(2, 6)}`
    setReviewComments((prev) => [...prev, { ...input, id }])
  }

  const removeReviewComment = (id: string) => {
    setReviewComments((prev) => prev.filter((item) => item.id !== id))
  }

  const sendQueuedReview = async () => {
    const items = reviewComments()
    if (items.length === 0 || !props.onSendPrompt) return
    const prompt = formatDiffReviewPrompt(items)
    if (!prompt) return
    setReviewComments([])
    await props.onSendPrompt(prompt)
  }

  const sendImmediateReviewComment = async (input: Omit<DiffReviewComment, "id">) => {
    if (!props.onSendPrompt) {
      addReviewComment(input)
      return
    }
    const prompt = formatDiffReviewPrompt([{ ...input, id: "rc_now" }])
    if (!prompt) return
    await props.onSendPrompt(prompt)
  }

  const refreshRepoAccounts = () => {
    if (!props.onFetchRepoAccounts || repoAccounts()) return
    void props
      .onFetchRepoAccounts()
      .then((res) => {
        if (res) setRepoAccounts(res)
      })
      .catch(() => {})
  }

  const checkPrFeedback = async (prNumber?: number) => {
    if (gitBusy()) return
    setGitBusy("prCheck")
    setGitNotice(undefined)
    setConfirmPrAction(undefined)
    refreshRepoAccounts()
    try {
      let parsed: PrFeedback | undefined
      let handledByEngine = false
      if (props.onFetchPrDetail) {
        try {
          const response = await props.onFetchPrDetail(prNumber)
          if (response) {
            handledByEngine = true
            if (response.pr) {
              parsed = prDetailToFeedback(response.pr)
            } else if (!response.repo.supported && response.repo.reason) {
              setPrFeedback(undefined)
              setGitNotice({ ok: false, text: response.repo.reason })
              return
            }
          }
        } catch (engineErr) {
          const message = engineErr instanceof Error ? engineErr.message : String(engineErr)
          if (!/unknown method|not found/i.test(message)) {
            throw engineErr
          }
        }
      }
      if (!handledByEngine) {
        const res = await props.onRunShell(buildFetchPrFeedbackCommand())
        parsed = parsePrFeedback(res.output)
      }
      if (props.onFetchPrList && !openPrsLoaded()) {
        void props
          .onFetchPrList()
          .then((listRes) => {
            if (listRes?.pulls) {
              setOpenPrs(listRes.pulls)
              setOpenPrsLoaded(true)
            }
          })
          .catch(() => {})
      }
      if (!parsed) {
        setPrFeedback(undefined)
        setGitNotice({ ok: false, text: desktop.t("git.noPr") })
        return
      }
      setPrFeedback(parsed)
      if (parsed.failedChecks.length === 0 && parsed.reviewNotes.length === 0) {
        const suffix = parsed.pendingChecks > 0 ? ` · ${desktop.t("git.prPending", { count: parsed.pendingChecks })}` : ""
        setGitNotice({
          ok: true,
          text: `${desktop.t("git.prAllGreen", { number: parsed.number })}${suffix}`,
          url: parsed.url,
        })
      }
    } catch (cause) {
      setPrFeedback(undefined)
      setGitNotice({ ok: false, text: cause instanceof Error ? cause.message : String(cause) })
    } finally {
      setGitBusy(undefined)
    }
  }

  const sendPrFeedbackToAi = async () => {
    const current = prFeedback()
    if (!current || !props.onSendPrompt) return
    const prompt = formatPrFeedbackPrompt(current, desktop.isZh())
    if (!prompt) return
    setPrFeedback(undefined)
    await props.onSendPrompt(prompt)
  }

  const sendPrReviewGuideToAi = async () => {
    const current = prFeedback()
    if (!current || !props.onSendPrompt) return
    const changedPaths = (props.vcsStatus?.files ?? []).map((item) => item.path)
    const prompt = formatPrReviewGuidePrompt(current, changedPaths, desktop.isZh())
    await props.onSendPrompt(prompt)
  }

  const openPrCreateForm = () => {
    if (prCreateOpen()) {
      setPrCreateOpen(false)
      return
    }
    refreshRepoAccounts()
    const draft = defaultPrDraft(
      props.vcsStatus?.branch,
      commitMessage(),
      (props.vcsStatus?.files ?? []).map((item) => item.path),
    )
    setPrDraftTitle(draft.title)
    setPrDraftHead(draft.head)
    setPrDraftBase(draft.base)
    setPrDraftBody(draft.body)
    setPrCreateOpen(true)
  }

  const submitCreatePr = async () => {
    if (gitBusy()) return
    const title = prDraftTitle().trim()
    const head = prDraftHead().trim()
    const base = prDraftBase().trim() || "main"
    if (!title || !head) return
    setGitBusy("pr")
    setGitNotice(undefined)
    try {
      if (props.onCreatePr) {
        const created = await props.onCreatePr({
          title,
          head,
          base,
          body: prDraftBody().trim() || undefined,
        })
        if (created) {
          setPrCreateOpen(false)
          setOpenPrsLoaded(false)
          setGitNotice({
            ok: true,
            text: desktop.t("git.prCreated", { number: created.number }),
            url: created.html_url || undefined,
          })
          props.onRefreshVcs()
          return
        }
      }
      const res = await props.onRunShell("gh pr create --fill")
      const ok = res.exitCode === 0
      const url = extractPrUrl(res.output)
      const firstLine =
        res.output
          .split(/\r?\n/)
          .map((line) => line.trim())
          .find(Boolean) ?? (ok ? "OK" : "Failed")
      setGitNotice({ ok, text: firstLine, url })
      if (ok) setPrCreateOpen(false)
      props.onRefreshVcs()
    } catch (cause) {
      setGitNotice({ ok: false, text: cause instanceof Error ? cause.message : String(cause) })
    } finally {
      setGitBusy(undefined)
    }
  }

  const submitPrComment = async () => {
    const current = prFeedback()
    const body = prCommentText().trim()
    if (!current || !body || !props.onCommentPr || gitBusy()) return
    setGitBusy("prComment")
    setGitNotice(undefined)
    try {
      const res = await props.onCommentPr(current.number, body)
      setPrCommentText("")
      setGitNotice({
        ok: true,
        text: desktop.t("git.prCommentPosted", { number: current.number }),
        url: res?.html_url || current.url,
      })
    } catch (cause) {
      setGitNotice({ ok: false, text: cause instanceof Error ? cause.message : String(cause) })
    } finally {
      setGitBusy(undefined)
    }
  }

  const submitPrMerge = async () => {
    const current = prFeedback()
    if (!current || !props.onMergePr || gitBusy()) return
    setGitBusy("prMerge")
    setConfirmPrAction(undefined)
    setGitNotice(undefined)
    try {
      await props.onMergePr(current.number, prMergeMethod())
      setPrFeedback((prev) => (prev ? { ...prev, state: "closed" } : prev))
      setOpenPrs((prev) => prev.filter((item) => item.number !== current.number))
      setGitNotice({
        ok: true,
        text: desktop.t("git.prMerged", { number: current.number }),
        url: current.url,
      })
      props.onRefreshVcs()
    } catch (cause) {
      setGitNotice({ ok: false, text: cause instanceof Error ? cause.message : String(cause) })
    } finally {
      setGitBusy(undefined)
    }
  }

  const submitPrClose = async () => {
    const current = prFeedback()
    if (!current || !props.onClosePr || gitBusy()) return
    setGitBusy("prClose")
    setConfirmPrAction(undefined)
    setGitNotice(undefined)
    try {
      const res = await props.onClosePr(current.number)
      setPrFeedback((prev) => (prev ? { ...prev, state: res?.state || "closed" } : prev))
      setOpenPrs((prev) => prev.filter((item) => item.number !== current.number))
      setGitNotice({
        ok: true,
        text: desktop.t("git.prClosed", { number: current.number }),
        url: res?.html_url || current.url,
      })
    } catch (cause) {
      setGitNotice({ ok: false, text: cause instanceof Error ? cause.message : String(cause) })
    } finally {
      setGitBusy(undefined)
    }
  }

  const discardSelectedFile = async (path: string, untracked: boolean) => {
    if (gitBusy()) return
    const command = buildDiscardFileCommand(path, untracked)
    if (!command) return
    setGitBusy("discard")
    setConfirmDiscardPath(undefined)
    setGitNotice(undefined)
    try {
      const res = await props.onRunShell(command)
      const ok = res.exitCode === 0
      setGitNotice({ ok, text: ok ? `Discarded ${path}` : res.output || "Discard failed" })
      if (ok) {
        setReviewComments((prev) => prev.filter((c) => c.path !== path))
        props.onRefreshVcs()
      }
    } catch (cause) {
      setGitNotice({ ok: false, text: cause instanceof Error ? cause.message : String(cause) })
    } finally {
      setGitBusy(undefined)
    }
  }

  const runGitAction = async (kind: "commit" | "push") => {
    if (gitBusy()) return
    const command = kind === "commit" ? buildGitCommitCommand(commitMessage()) : "git push -u origin HEAD"
    if (!command) return
    setGitBusy(kind)
    setGitNotice(undefined)
    try {
      const res = await props.onRunShell(command)
      const ok = res.exitCode === 0
      const url = extractPrUrl(res.output)
      const firstLine =
        res.output
          .split(/\r?\n/)
          .map((line) => line.trim())
          .find(Boolean) ?? (ok ? "OK" : "Failed")
      setGitNotice({ ok, text: firstLine, url })
      if (ok && kind === "commit") setCommitMessage("")
      props.onRefreshVcs()
    } catch (cause) {
      setGitNotice({ ok: false, text: cause instanceof Error ? cause.message : String(cause) })
    } finally {
      setGitBusy(undefined)
    }
  }

  const acpUsageSummary = createMemo(() => summarizeAcpSessionUsage(props.acpSession))
  const acpPlanEntries = createMemo(() => props.acpSession?.plan ?? [])
  const acpOpenStepsCount = createMemo(() => {
    if (!props.acpSession) return 0
    const plan = acpPlanEntries()
    if (plan.length > 0) {
      return plan.filter((entry) => entry.status !== "completed" && entry.status !== "cancelled").length
    }
    return acpUsageSummary().toolCalls
  })

  const todos = createMemo(() => extractSessionTodos(props.sessionState))
  const openTodosCount = createMemo(() => (props.acpSession ? acpOpenStepsCount() : countOpenTodos(todos())))
  const completedTodos = createMemo(() => todos().filter((item) => item.status === "completed").length)
  const files = createMemo(() => props.vcsStatus?.files ?? [])
  const latestScopedFiles = createMemo(() =>
    filterFilesByScope(files(), "latest", props.latestTurnPaths ?? new Set<string>()),
  )
  const visibleFiles = createMemo(() => {
    if (diffScope() === "latest" && (props.latestTurnPaths?.size ?? 0) > 0) {
      return latestScopedFiles()
    }
    return files()
  })

  // Context window: when an external ACP session is open, prefer its ACP telemetry;
  // otherwise prefer live native event telemetry, falling back to `usage.context`.
  const effectiveContext = createMemo<SessionContextUsage | undefined>(() => {
    if (props.acpSession) {
      const acpCtx = props.acpSession.contextUsage
      const summary = acpUsageSummary()
      if (acpCtx && (acpCtx.used > 0 || acpCtx.size > 0)) {
        return {
          tokens: acpCtx.used,
          window: acpCtx.size > 0 ? acpCtx.size : undefined,
          cacheHitRatio: summary.cacheHitRatio,
          parts: [],
        }
      }
      if (summary.inputTokens > 0) {
        return {
          tokens: summary.inputTokens,
          cacheHitRatio: summary.cacheHitRatio,
          parts: [],
        }
      }
      return undefined
    }
    if (props.contextUsage) return props.contextUsage
    const raw = props.usage
    if (!raw || typeof raw !== "object") return undefined
    const ctx = raw.context as Record<string, unknown> | undefined
    if (!ctx || typeof ctx !== "object") return undefined
    const tokens = typeof ctx.tokens === "number" ? ctx.tokens : undefined
    if (tokens === undefined) return undefined
    const windowSize = typeof ctx.window === "number" ? ctx.window : undefined
    const cacheDiag = raw.cacheDiagnostics as { hitRatio?: unknown } | undefined
    const hitRatio = typeof cacheDiag?.hitRatio === "number" ? cacheDiag.hitRatio : undefined
    const partsRaw = Array.isArray(ctx.parts) ? ctx.parts : []
    const parts = partsRaw
      .filter((p): p is { kind: string; tokens: number } => Boolean(p && typeof (p as { kind?: unknown }).kind === "string" && typeof (p as { tokens?: unknown }).tokens === "number"))
      .map((p) => ({ kind: p.kind, tokens: p.tokens }))
    return { tokens, window: windowSize, cacheHitRatio: hitRatio, parts }
  })

  const crossAgentSavings = createMemo(() =>
    buildCrossAgentSavingsSummary(props.hourlyUsage, externalSync(), effectiveContext()?.cacheHitRatio),
  )

  const contextPercent = createMemo(() => {
    const ctx = effectiveContext()
    if (!ctx || !ctx.window || ctx.window <= 0) return undefined
    return Math.min(100, (ctx.tokens / ctx.window) * 100)
  })

  const [compilerDiagOpen, setCompilerDiagOpen] = createSignal(false)
  const contextCompiler = createMemo(() =>
    analyzeContextCompiler(props.usage, effectiveContext(), desktop.isZh()),
  )

  // Session Billing & Usage
  const sessionBilling = createMemo(() => {
    const raw = props.usage
    if (!raw || typeof raw !== "object") {
      return {
        costs: [] as Array<{ currency: string; amount: number }>,
        pricedTurns: 0,
        unpricedTurns: 0,
        turns: 0,
        budget: undefined as { remaining?: number; limit?: number; currency?: string } | undefined,
      }
    }
    const cost = (raw.cost ?? {}) as {
      byCurrency?: Array<{ currency?: string; amount?: number }>
      pricedTurns?: number
      unpricedTurns?: number
    }
    const costs = Array.isArray(cost.byCurrency)
      ? cost.byCurrency
          .filter((entry) => typeof entry?.amount === "number")
          .map((entry) => ({
            currency: entry.currency ?? "USD",
            amount: entry.amount as number,
          }))
      : []
    const turns = typeof raw.turns === "number" ? raw.turns : 0
    const pricedTurns = typeof cost.pricedTurns === "number" ? cost.pricedTurns : costs.length > 0 ? turns : 0
    const unpricedTurns = typeof cost.unpricedTurns === "number" ? cost.unpricedTurns : Math.max(0, turns - pricedTurns)
    const budgetRaw = raw.budget as Record<string, unknown> | null | undefined
    const budget =
      budgetRaw && typeof budgetRaw === "object" && (typeof budgetRaw.limit === "number" || typeof budgetRaw.remaining === "number")
        ? {
            limit: typeof budgetRaw.limit === "number" ? budgetRaw.limit : undefined,
            remaining: typeof budgetRaw.remaining === "number" ? budgetRaw.remaining : undefined,
            currency: typeof budgetRaw.currency === "string" ? budgetRaw.currency : "USD",
          }
        : undefined
    return { costs, pricedTurns, unpricedTurns, turns, budget }
  })

  type MetricKind = "turns" | "tools" | "input" | "output" | "reasoning" | "cache"
  const metricIcon = (kind: MetricKind) => {
    if (kind === "turns") return <RepeatIcon class="size-3 shrink-0 text-v2-text-text-faint" />
    if (kind === "tools") return <WrenchIcon class="size-3 shrink-0 text-v2-text-text-faint" />
    if (kind === "input") return <ArrowDownLeftIcon class="size-3 shrink-0 text-v2-text-text-faint" />
    if (kind === "output") return <ArrowUpRightIcon class="size-3 shrink-0 text-v2-text-text-faint" />
    if (kind === "reasoning") return <BrainIcon class="size-3 shrink-0 text-v2-text-text-faint" />
    return <ZapIcon class="size-3 shrink-0 miao-accent-text opacity-80" />
  }

  const sessionMetrics = createMemo(() => {
    const raw = props.usage
    if (!raw || typeof raw !== "object") return []
    const out: Array<{ kind: MetricKind; label: string; value: string }> = []
    const tokens = (raw.tokens ?? {}) as Record<string, unknown>
    const tools = (raw.tools ?? {}) as Record<string, unknown>

    if (typeof raw.turns === "number") out.push({ kind: "turns", label: desktop.isZh() ? "轮次" : "Turns", value: raw.turns.toLocaleString() })
    if (typeof tools.calls === "number") {
      const failSuffix = typeof tools.failures === "number" && tools.failures > 0 ? ` (${tools.failures} err)` : ""
      out.push({ kind: "tools", label: desktop.isZh() ? "工具调用" : "Tools", value: `${tools.calls.toLocaleString()}${failSuffix}` })
    }
    if (typeof tokens.input === "number") out.push({ kind: "input", label: desktop.isZh() ? "输入" : "Input", value: compactTokens(tokens.input) })
    if (typeof tokens.output === "number") out.push({ kind: "output", label: desktop.isZh() ? "输出" : "Output", value: compactTokens(tokens.output) })
    if (typeof tokens.reasoning === "number" && tokens.reasoning > 0) {
      out.push({ kind: "reasoning", label: desktop.isZh() ? "推理" : "Reasoning", value: compactTokens(tokens.reasoning) })
    }
    if (typeof tokens.cacheRead === "number" && tokens.cacheRead > 0) {
      out.push({ kind: "cache", label: desktop.isZh() ? "缓存读取" : "Cache Read", value: compactTokens(tokens.cacheRead) })
    }
    return out
  })

  // 24h Histogram with 95th-percentile normalization (matching miao-tui)
  const hourlyBuckets = createMemo(() => {
    const buckets = props.hourlyUsage?.buckets ?? []
    const nonZero = buckets.map((b) => b.tokens ?? 0).filter((t) => t > 0).sort((a, b) => a - b)
    const p95 = nonZero.length > 0 ? nonZero[Math.min(nonZero.length - 1, Math.floor(nonZero.length * 0.95))] : 1
    return buckets.map((b, idx) => {
      const tokens = b.tokens ?? 0
      const pct = tokens <= 0 ? 4 : Math.max(10, Math.min(100, Math.round((tokens / Math.max(1, p95)) * 100)))
      return {
        tokens,
        turns: b.turns ?? 0,
        costUsd: (b.cost_micros ?? 0) / 1_000_000,
        pct,
        isCurrentHour: idx === buckets.length - 1,
        isPeak: tokens > p95,
        hour: b.start_ms
          ? new Date(b.start_ms).toLocaleTimeString(desktop.isZh() ? "zh-CN" : "en-US", {
              hour: "2-digit",
              minute: "2-digit",
            })
          : "",
      }
    })
  })

  const dailyProviders = createMemo(() => {
    const providers = props.hourlyUsage?.providers ?? []
    return providers
      .filter((p) => (p.cost_micros ?? 0) > 0 || (p.saved_micros ?? 0) > 0 || (p.rated_turns ?? 0) > 0)
      .map((p) => ({
        provider: p.provider ?? "default",
        currency: (p.currency || "USD").toUpperCase(),
        cost: (p.cost_micros ?? 0) / 1_000_000,
        saved: (p.saved_micros ?? 0) / 1_000_000,
        ratedTurns: p.rated_turns ?? 0,
      }))
  })

  // Group 24h billing totals by native currency (never mixing CNY & USD)
  const dailyCurrencyTotals = createMemo(() => {
    const map = new Map<string, { currency: string; spent: number; saved: number }>()
    for (const p of dailyProviders()) {
      const existing = map.get(p.currency) ?? { currency: p.currency, spent: 0, saved: 0 }
      existing.spent += p.cost
      existing.saved += p.saved
      map.set(p.currency, existing)
    }
    if (map.size === 0 && (props.hourlyUsage?.totals?.cost_micros ?? 0) > 0) {
      map.set("USD", {
        currency: "USD",
        spent: (props.hourlyUsage!.totals!.cost_micros ?? 0) / 1_000_000,
        saved: 0,
      })
    }
    return Array.from(map.values())
  })

  const dailyModels = createMemo(() => {
    const models = props.hourlyUsage?.models ?? []
    const currencyByProvider = new Map<string, string>()
    for (const p of dailyProviders()) {
      currencyByProvider.set(p.provider, p.currency)
    }
    return models
      .filter((m) => (m.model ?? "").length > 0)
      .slice(0, 8)
      .map((m) => {
        const input = m.input ?? 0
        const output = m.output ?? 0
        const cacheRead = m.cache_read ?? 0
        const hitPct = input > 0 ? Math.round((Math.min(cacheRead, input) / input) * 100) : undefined
        const provider = m.provider ?? ""
        const costAmount = (m.cost_micros ?? 0) / 1_000_000
        const currency = currencyByProvider.get(provider) ?? "USD"
        return {
          name: m.model ?? "",
          provider,
          input,
          output,
          tokens: input + output,
          turns: m.turns ?? 0,
          costAmount,
          currency,
          hitPct,
        }
      })
  })

  const providerMeters = createMemo(() => resolveProviderMeters(props.quota, props.activeProvider, props.miaoWallet))
  const [pricingNow, setPricingNow] = createSignal(new Date())
  const [savingsModalOpen, setSavingsModalOpen] = createSignal(false)
  const [savingsBusy, setSavingsBusy] = createSignal(false)
  const [savingsNotice, setSavingsNotice] = createSignal<string | undefined>()

  const defaultBudgetCurrency = () => sessionBilling().costs[0]?.currency ?? (desktop.isZh() ? "CNY" : "USD")
  const [budgetGuard, setBudgetGuard] = createSignal<SessionBudgetGuard>(
    loadSessionBudgetGuard(desktop.isZh() ? "CNY" : "USD"),
  )
  const [budgetEditing, setBudgetEditing] = createSignal(false)
  const [budgetDraft, setBudgetDraft] = createSignal(String(budgetGuard().limit))

  const updateBudgetGuard = (next: SessionBudgetGuard) => {
    setBudgetGuard(next)
    saveSessionBudgetGuard(next)
  }

  const sessionSpentInGuardCurrency = createMemo(() => {
    const cur = budgetGuard().currency
    const match = sessionBilling().costs.find((entry) => entry.currency.toUpperCase() === cur.toUpperCase())
    return match?.amount ?? sessionBilling().costs[0]?.amount ?? 0
  })

  const budgetEval = createMemo(() => evaluateBudgetStatus(sessionSpentInGuardCurrency(), budgetGuard()))

  const [verifyCmd, setVerifyCmd] = createSignal(loadWorkspaceVerifyCommand(props.workspace ?? ""))
  const [verifyRunning, setVerifyRunning] = createSignal(false)
  const [verifyResult, setVerifyResult] = createSignal<
    { command: string; ok: boolean; exitCode?: number; output: string; durationMs?: number } | undefined
  >()

  const setAndSaveVerifyCmd = (next: string) => {
    setVerifyCmd(next)
    if (props.workspace) saveWorkspaceVerifyCommand(props.workspace, next)
  }

  const runVerifyCommand = async (override?: string) => {
    const cmd = (override ?? verifyCmd()).trim()
    if (!cmd || verifyRunning()) return
    setAndSaveVerifyCmd(cmd)
    setVerifyRunning(true)
    try {
      const res = await props.onRunShell(cmd)
      const ok = (res.exitCode ?? 0) === 0
      setVerifyResult({
        command: cmd,
        ok,
        exitCode: res.exitCode,
        output: res.output,
        durationMs: res.durationMs,
      })
    } catch (cause) {
      setVerifyResult({
        command: cmd,
        ok: false,
        exitCode: 1,
        output: cause instanceof Error ? cause.message : String(cause),
      })
    } finally {
      setVerifyRunning(false)
    }
  }

  const sendVerifyFailureToAi = async () => {
    const res = verifyResult()
    if (!res || res.ok || !props.onSendPrompt) return
    const prompt = buildVerifyFixPrompt({
      command: res.command,
      exitCode: res.exitCode,
      output: res.output,
      isZh: desktop.isZh(),
    })
    await props.onSendPrompt(prompt)
  }

  const pricingWindow = createMemo(() => getMiaoPricingWindow(pricingNow(), desktop.isZh()))
  const pricingTimer = window.setInterval(() => setPricingNow(new Date()), 30_000)
  onCleanup(() => window.clearInterval(pricingTimer))
  const activeProviderId = () => providerMeters().activeId
  const matchingQuotaProviders = () => providerMeters().matchingPlanRows
  const matchingBalanceProviders = () => providerMeters().matchingBalanceRows
  const isPlanProvider = () => providerMeters().isPlanProvider
  const showPlanQuotaCard = () => providerMeters().showPlanQuotaCard

  const activeDailyProviders = createMemo(() => {
    const id = activeProviderId()
    const list = dailyProviders()
    if (!id) return list
    const matched = list.filter((row) => normalizeProviderId(row.provider) === id)
    return matched.length > 0 ? matched : list
  })

  const activeDailyModels = createMemo(() => {
    const id = activeProviderId()
    const list = dailyModels()
    if (!id) return list
    const matched = list.filter((m) => normalizeProviderId(m.provider) === id)
    return matched.length > 0 ? matched : list
  })

  const savingsCardSvg = createMemo(() => {
    const totals = dailyCurrencyTotals()
    const spentLabel =
      totals.length > 0
        ? totals.map((entry) => formatMoney(entry.spent, entry.currency)).join(" + ")
        : desktop.isZh()
          ? "¥0.00"
          : "$0.00"
    const savedEntries = totals.filter((entry) => entry.saved > 0)
    const savedLabel =
      savedEntries.length > 0
        ? savedEntries.map((entry) => formatMoney(entry.saved, entry.currency)).join(" + ")
        : totals.length > 0
          ? formatMoney(0, totals[0].currency)
          : desktop.isZh()
            ? "¥0.00"
            : "$0.00"
    const rawRatio = props.hourlyUsage?.totals?.cache_hit_ratio ?? props.contextUsage?.cacheHitRatio
    const cacheHitPct = typeof rawRatio === "number" ? Math.round(rawRatio * 100) : undefined
    const now = new Date()
    const dateLabel = `${String(now.getMonth() + 1).padStart(2, "0")}-${String(now.getDate()).padStart(2, "0")}`
    return buildSavingsCardSvg({
      isZh: desktop.isZh(),
      periodLabel: "24h",
      dateLabel,
      spentLabel,
      savedLabel,
      cacheHitPct,
      turns: props.hourlyUsage?.totals?.turns ?? sessionBilling().turns,
      tokensLabel: compactTokens(props.hourlyUsage?.totals?.tokens ?? 0),
      topModels: activeDailyModels().slice(0, 3).map((m) => ({
        name: m.name,
        turns: m.turns,
        hitPct: m.hitPct,
      })),
    })
  })

  const downloadSavingsPng = async () => {
    setSavingsBusy(true)
    setSavingsNotice(undefined)
    try {
      const blob = await renderSavingsCardPngBlob(savingsCardSvg())
      const url = URL.createObjectURL(blob)
      const anchor = document.createElement("a")
      anchor.href = url
      anchor.download = `miao-savings-${new Date().toISOString().slice(0, 10)}.png`
      document.body.appendChild(anchor)
      anchor.click()
      anchor.remove()
      window.setTimeout(() => URL.revokeObjectURL(url), 5000)
    } finally {
      setSavingsBusy(false)
    }
  }

  const copySavingsPng = async () => {
    setSavingsBusy(true)
    setSavingsNotice(undefined)
    try {
      const blob = await renderSavingsCardPngBlob(savingsCardSvg())
      const ClipboardItemCtor = window.ClipboardItem
      if (ClipboardItemCtor && navigator.clipboard?.write) {
        await navigator.clipboard.write([new ClipboardItemCtor({ "image/png": blob })])
        setSavingsNotice(desktop.t("savingsCard.copied"))
        window.setTimeout(() => setSavingsNotice(undefined), 2400)
        return
      }
      await downloadSavingsPng()
      setSavingsNotice(desktop.t("savingsCard.copyFailed"))
    } catch {
      await downloadSavingsPng().catch(() => {})
      setSavingsNotice(desktop.t("savingsCard.copyFailed"))
    } finally {
      setSavingsBusy(false)
    }
  }

  const runShellCommand = async (overrideCmd?: string) => {
    const cmd = (overrideCmd ?? shellInput()).trim()
    if (!cmd || shellRunning()) return
    setShellRunning(true)
    try {
      const res = await props.onRunShell(cmd)
      setShellLog((prev) => [{ cmd, out: res.output, exitCode: res.exitCode, durationMs: res.durationMs }, ...prev].slice(0, 10))
      if (overrideCmd === undefined) setShellInput("")
    } catch (cause) {
      const message = cause instanceof Error ? cause.message : String(cause)
      setShellLog((prev) => [{ cmd, out: `Error: ${message}`, exitCode: 1 }, ...prev].slice(0, 10))
    } finally {
      setShellRunning(false)
    }
  }

  const tabIcon = (id: InspectorTab) => {
    if (id === "usage") return <BarChartIcon class="size-3.5 shrink-0" />
    if (id === "plan") return <ListChecksIcon class="size-3.5 shrink-0" />
    if (id === "changes") return <GitBranchIcon class="size-3.5 shrink-0" />
    return <TerminalIcon class="size-3.5 shrink-0" />
  }

  const tabs: Array<{ id: InspectorTab; label: () => string; badge?: () => number }> = [
    { id: "usage", label: () => desktop.t("inspector.usageTab") },
    { id: "plan", label: () => desktop.t("inspector.plan"), badge: () => openTodosCount() },
    { id: "changes", label: () => desktop.t("inspector.changes"), badge: () => files().length },
    { id: "activity", label: () => desktop.t("inspector.activity"), badge: () => props.artifacts.length },
  ]

  return (
    <aside
      data-rail="right"
      data-open={props.open ? "true" : "false"}
      aria-hidden={!props.open}
      class="miao-rail miao-rail-right border-l border-v2-border-border-muted/60 bg-v2-background-bg-deep"
    >
      <div class="miao-rail-inner flex w-[360px] flex-col">
        {/* Tab Strip */}
        <div class="flex h-12 shrink-0 items-center gap-0.5 border-b border-v2-border-border-muted/60 px-2">
          <div class="flex min-w-0 flex-1 items-center gap-0.5">
            <For each={tabs}>
              {(item) => {
                const active = () => props.tab === item.id
                const count = () => item.badge?.() ?? 0
                return (
                  <button
                    type="button"
                    class="miao-press inline-flex h-7 flex-auto items-center justify-center gap-1 whitespace-nowrap rounded-lg px-1.5 text-[12px] font-medium"
                    classList={{
                      "bg-v2-background-bg-base text-v2-text-text-base shadow-xs": active(),
                      "text-v2-text-text-muted hover:bg-v2-background-bg-layer-01 hover:text-v2-text-text-base": !active(),
                    }}
                    onClick={() => props.onTabChange(item.id)}
                  >
                    <span class="shrink-0" classList={{ "miao-accent-text": active() }}>
                      {tabIcon(item.id)}
                    </span>
                    <span class="whitespace-nowrap">{item.label()}</span>
                    <Show when={count() > 0}>
                      <span class="shrink-0 rounded-full bg-v2-background-bg-layer-02 px-1 py-0.5 text-[10.5px] leading-none text-v2-text-text-muted">
                        {count() > 99 ? "99+" : count()}
                      </span>
                    </Show>
                  </button>
                )
              }}
            </For>
          </div>
          <button
            type="button"
            class="miao-press inline-flex size-7 shrink-0 items-center justify-center rounded-lg text-v2-text-text-faint hover:bg-v2-background-bg-layer-01 hover:text-v2-text-text-base"
            title={`${desktop.t("inspector.collapse")} (Ctrl+J)`}
            onClick={props.onClose}
          >
            <XIcon class="size-3.5" />
          </button>
        </div>

        <div class="min-h-0 flex-1 overflow-y-auto p-3.5">
          {/* Usage, Billing & Context Dashboard */}
          <Show when={props.tab === "usage"}>
            <div class="miao-tab-enter flex flex-col gap-3.5">
              {/* 1. Context Window Card */}
              <div class="rounded-2xl border border-v2-border-border-muted/75 bg-v2-background-bg-base p-3.5">
                <div class="flex items-center justify-between gap-2">
                  <div class="flex items-center gap-1.5">
                    <GaugeIcon class="size-3.5 shrink-0 miao-accent-text opacity-85" />
                    <span class="miao-kicker text-v2-text-text-faint">{desktop.t("inspector.context")}</span>
                  </div>
                  <div class="flex items-center gap-1">
                    <Show when={!props.acpSession && props.hasActiveSession && props.onCompactSession}>
                      <button
                        type="button"
                        class="miao-press rounded-md border border-v2-border-border-muted/80 bg-v2-background-bg-deep/70 px-1.5 py-0.5 text-[10.5px] font-medium text-v2-text-text-muted hover:border-v2-border-border-strong hover:text-v2-text-text-base"
                        onClick={() => props.onCompactSession?.()}
                      >
                        {desktop.t("inspector.compactNow")}
                      </button>
                    </Show>
                    <button
                      type="button"
                      class="miao-press inline-flex size-6 items-center justify-center rounded-md text-v2-text-text-faint hover:bg-v2-background-bg-layer-01 hover:text-v2-text-text-base"
                      title="Refresh"
                      onClick={() => {
                        if (props.acpSession && props.onRefreshAcpProbe) {
                          props.onRefreshAcpProbe()
                        } else {
                          props.onRefreshUsage()
                        }
                      }}
                    >
                      <RefreshIcon class={`size-3 ${props.acpSession && props.acpProbing ? "animate-spin" : ""}`} />
                    </button>
                  </div>
                </div>
                <Show
                  when={effectiveContext()}
                  fallback={
                    <p class="mt-2 text-11-regular text-v2-text-text-faint">{desktop.t("inspector.noUsage")}</p>
                  }
                >
                  {(ctx) => (
                    <div class="mt-2.5 flex flex-col gap-2">
                      <div class="flex items-baseline justify-between gap-2 font-mono">
                        <span class="text-14-medium tracking-tight text-v2-text-text-base">
                          {compactTokens(ctx().tokens)}
                          <Show when={ctx().window}>
                            <span class="text-11-regular text-v2-text-text-faint"> / {compactTokens(ctx().window!)}</span>
                          </Show>
                        </span>
                        <Show when={contextPercent() !== undefined}>
                          <span class="text-11-medium text-v2-text-text-muted">
                            {contextPercent()! < 1 ? contextPercent()!.toFixed(1) : Math.round(contextPercent()!)}%
                          </span>
                        </Show>
                      </div>
                      <Show when={contextPercent() !== undefined}>
                        <div class="h-1.5 w-full overflow-hidden rounded-full bg-v2-background-bg-layer-02">
                          <div
                            class="miao-bar-grow h-full rounded-full"
                            classList={{
                              "miao-accent-bg opacity-80": contextPercent()! < 75,
                              "miao-accent-bg": contextPercent()! >= 75 && contextPercent()! < 90,
                              "bg-v2-text-text-base": contextPercent()! >= 90,
                            }}
                            style={{ width: `${Math.max(2, contextPercent()!)}%` }}
                          />
                        </div>
                      </Show>
                      <div class="flex flex-wrap items-center gap-1.5 pt-0.5 text-[11px] text-v2-text-text-faint">
                        <Show when={ctx().cacheHitRatio !== undefined}>
                          <span
                            class="rounded-md px-1.5 py-0.5 font-mono font-medium"
                            classList={{
                              "bg-emerald-500/15 text-emerald-700 dark:text-emerald-300":
                                contextCompiler().grade === "optimal",
                              "miao-accent-pill": contextCompiler().grade === "healthy",
                              "miao-rust-pill": contextCompiler().grade === "degraded",
                              "bg-v2-background-bg-layer-01 text-v2-text-text-muted":
                                contextCompiler().grade === "cold",
                            }}
                          >
                            {desktop.t("inspector.cacheHit")} {Math.round(ctx().cacheHitRatio! * 100)}%
                          </span>
                        </Show>
                        <Show when={contextCompiler().toolBloatWarning}>
                          <span class="miao-rust-pill rounded-md px-1.5 py-0.5 text-[10px] font-medium">
                            {desktop.t("compiler.toolBloatBadge")}
                          </span>
                        </Show>
                        <For each={ctx().parts.slice(0, 4)}>
                          {(part) => (
                            <span class="rounded-md bg-v2-background-bg-layer-01 px-1.5 py-0.5 font-mono">
                              {part.kind} {compactTokens(part.tokens)}
                            </span>
                          )}
                        </For>
                      </div>

                      {/* Cache-Aware Context Compiler Prefix Split & Diagnostics */}
                      <Show when={contextCompiler().hasDiagnostics}>
                        <div class="mt-1 flex flex-col gap-1.5 rounded-xl border border-v2-border-border-muted/65 bg-v2-background-bg-deep/65 p-2.5">
                          <Show when={contextCompiler().totalPartTokens > 0}>
                            <div class="flex flex-col gap-1">
                              <div class="flex items-center justify-between gap-2 text-[10px] text-v2-text-text-faint">
                                <span>
                                  {desktop.t("compiler.stablePrefix")} {contextCompiler().stablePct}% (
                                  {compactTokens(contextCompiler().stableTokens)})
                                </span>
                                <span>
                                  {desktop.t("compiler.volatileTail")} {contextCompiler().volatilePct}% (
                                  {compactTokens(contextCompiler().volatileTokens)})
                                </span>
                              </div>
                              <div class="flex h-1.5 w-full overflow-hidden rounded-full bg-v2-background-bg-layer-02">
                                <div
                                  class="h-full bg-emerald-500/75"
                                  style={{ width: `${contextCompiler().stablePct}%` }}
                                />
                                <div
                                  class="h-full bg-amber-500/75"
                                  style={{ width: `${contextCompiler().volatilePct}%` }}
                                />
                              </div>
                            </div>
                          </Show>

                          <button
                            type="button"
                            class="flex items-center justify-between gap-2 text-[10.5px] font-medium text-v2-text-text-muted hover:text-v2-text-text-base"
                            onClick={() => setCompilerDiagOpen((v) => !v)}
                          >
                            <span class="inline-flex items-center gap-1.5">
                              <span>{desktop.t("compiler.diagnosticsToggle")}</span>
                              <Show when={contextCompiler().grade !== "cold"}>
                                <span
                                  class="rounded-full px-1.5 py-0.5 text-[9.5px]"
                                  classList={{
                                    "bg-emerald-500/15 text-emerald-700 dark:text-emerald-300":
                                      contextCompiler().grade === "optimal",
                                    "miao-accent-pill": contextCompiler().grade === "healthy",
                                    "miao-rust-pill": contextCompiler().grade === "degraded",
                                  }}
                                >
                                  {contextCompiler().grade === "optimal"
                                    ? desktop.t("compiler.gradeOptimal")
                                    : contextCompiler().grade === "healthy"
                                      ? desktop.t("compiler.gradeHealthy")
                                      : desktop.t("compiler.gradeDegraded")}
                                </span>
                              </Show>
                            </span>
                            <span class="font-mono text-[10px] text-v2-text-text-faint">
                              {compilerDiagOpen() ? "−" : "+"}
                            </span>
                          </button>

                          <Show when={compilerDiagOpen() || contextCompiler().grade === "degraded"}>
                            <div class="flex flex-col gap-1.5 border-t border-v2-border-border-muted/60 pt-1.5 text-[10.5px] text-v2-text-text-muted">
                              <div class="flex flex-wrap items-center gap-1.5 font-mono text-[10px]">
                                <span class="rounded bg-v2-background-bg-base px-1.5 py-0.5">
                                  {desktop.t("compiler.warmTurns", { count: contextCompiler().warmTurns })}
                                </span>
                                <Show when={contextCompiler().expectedRebuilds > 0}>
                                  <span class="rounded bg-v2-background-bg-base px-1.5 py-0.5">
                                    {desktop.t("compiler.rebuilds", { count: contextCompiler().expectedRebuilds })}
                                  </span>
                                </Show>
                                <Show when={contextCompiler().missTurns > 0}>
                                  <span class="miao-rust-pill rounded px-1.5 py-0.5">
                                    {desktop.t("compiler.misses", {
                                      turns: contextCompiler().missTurns,
                                      tokens: compactTokens(contextCompiler().missTokens),
                                    })}
                                  </span>
                                </Show>
                                <Show when={contextCompiler().coldMedianMinutes !== undefined}>
                                  <span class="rounded bg-v2-background-bg-base px-1.5 py-0.5">
                                    {desktop.t("compiler.coldGap", {
                                      mins: Math.round(contextCompiler().coldMedianMinutes!),
                                    })}
                                  </span>
                                </Show>
                              </div>

                              <Show when={contextCompiler().lastInvalidation}>
                                {(inv) => (
                                  <div class="text-[10.5px] text-v2-text-text-faint">
                                    {desktop.t("compiler.lastBreak")}:{" "}
                                    <span class="font-medium text-v2-text-text-base">{inv().label}</span>
                                  </div>
                                )}
                              </Show>

                              <Show when={contextCompiler().missCauses.length > 0}>
                                <div class="flex flex-wrap items-center gap-1">
                                  <span class="text-[10px] text-v2-text-text-faint">
                                    {desktop.t("compiler.missCausesTitle")}:
                                  </span>
                                  <For each={contextCompiler().missCauses.slice(0, 4)}>
                                    {(item) => (
                                      <span class="rounded bg-v2-background-bg-base px-1.5 py-0.5 text-[10px] text-v2-text-text-base">
                                        {item.label} ×{item.count}
                                      </span>
                                    )}
                                  </For>
                                </div>
                              </Show>

                              <Show when={contextCompiler().recommendations.length > 0}>
                                <div class="flex flex-col gap-1 rounded-lg bg-v2-background-bg-base/80 p-2 text-[10.5px] leading-snug text-v2-text-text-base">
                                  <span class="text-[9.5px] font-semibold uppercase tracking-wide text-v2-text-text-faint">
                                    {desktop.t("compiler.adviceTitle")}
                                  </span>
                                  <For each={contextCompiler().recommendations}>
                                    {(tip) => <div>• {tip}</div>}
                                  </For>
                                </div>
                              </Show>
                            </div>
                          </Show>
                        </div>
                      </Show>
                    </div>
                  )}
                </Show>
              </div>

              {/* 2. External ACP Subscription Quota Card (/usage-style) */}
              <Show when={props.acpSession}>
                {(acpSession) => (
                  <Show when={(props.acpPlanQuota?.groups.length ?? 0) > 0 || props.acpQuotaLoading || props.acpProbing}>
                    <div class="rounded-2xl border border-v2-border-border-muted/75 bg-v2-background-bg-base p-3.5">
                      <div class="flex items-center justify-between gap-2">
                        <div class="flex min-w-0 items-center gap-1.5">
                          <SparklesIcon class="size-3.5 shrink-0 miao-accent-text opacity-90" />
                          <span class="miao-kicker truncate text-v2-text-text-faint">
                            {desktop.isZh() ? "订阅额度 · /usage" : "Subscription Quota · /usage"}
                          </span>
                        </div>
                        <div class="flex shrink-0 items-center gap-1.5">
                          <Show when={props.acpTier || acpSession().tier}>
                            {(tier) => (
                              <span
                                class="rounded-full px-2 py-0.5 text-[10px] font-medium"
                                style={{ background: "rgba(16, 185, 129, 0.12)", color: "#059669" }}
                              >
                                {tier()}
                              </span>
                            )}
                          </Show>
                          <Show when={props.onRefreshAcpQuota || props.onRefreshAcpProbe}>
                            <button
                              type="button"
                              class="miao-press inline-flex size-6 items-center justify-center rounded-md text-v2-text-text-faint hover:bg-v2-background-bg-layer-01 hover:text-v2-text-text-base"
                              title={desktop.isZh() ? "刷新订阅额度" : "Refresh subscription quota"}
                              onClick={() => {
                                if (props.onRefreshAcpQuota) props.onRefreshAcpQuota()
                                else props.onRefreshAcpProbe?.()
                              }}
                            >
                              <RefreshIcon class={`size-3 ${props.acpQuotaLoading || props.acpProbing ? "animate-spin" : ""}`} />
                            </button>
                          </Show>
                        </div>
                      </div>

                      <Show
                        when={(props.acpPlanQuota?.groups.length ?? 0) > 0}
                        fallback={
                          <p class="mt-2.5 text-11-regular text-v2-text-text-faint">
                            {desktop.isZh() ? "正在同步本机 /usage 订阅额度…" : "Loading subscription quota from local CLI…"}
                          </p>
                        }
                      >
                        <div class="mt-2.5 flex flex-col gap-2.5">
                          <For each={props.acpPlanQuota?.groups ?? []}>
                            {(group) => (
                              <div class="flex flex-col gap-2 rounded-xl border border-v2-border-border-muted/65 bg-v2-background-bg-deep/70 p-2.5">
                                <div class="min-w-0">
                                  <div class="text-12-medium text-v2-text-text-base">{group.name}</div>
                                  <Show when={group.description}>
                                    {(desc) => (
                                      <div class="mt-0.5 text-[10.5px] leading-snug text-v2-text-text-faint">
                                        {desc().replace(/^Models within this group:\s*/i, "")}
                                      </div>
                                    )}
                                  </Show>
                                </div>

                                <div class="flex flex-col gap-2">
                                  <For each={group.buckets}>
                                    {(bucket) => {
                                      const remainingPct = () =>
                                        Math.max(0, Math.min(100, Math.round(bucket.remaining_fraction * 100)))
                                      const resetLabel = () =>
                                        formatAcpQuotaReset(bucket.reset_time, desktop.isZh(), pricingNow().getTime())
                                      const low = () => remainingPct() <= 15
                                      const warn = () => !low() && remainingPct() <= 40
                                      const barColor = () => (low() ? "#ef4444" : warn() ? "#f59e0b" : "#10b981")
                                      const textColor = () => (low() ? "#e11d48" : warn() ? "#d97706" : "#059669")
                                      return (
                                        <div
                                          class="flex flex-col gap-1"
                                          title={bucket.description ?? bucket.name}
                                        >
                                          <div class="flex items-center justify-between gap-2 text-[11px]">
                                            <span class="truncate text-v2-text-text-muted">
                                              {formatAcpQuotaBucketLabel(bucket, desktop.isZh())}
                                            </span>
                                            <span class="shrink-0 font-mono text-v2-text-text-base">
                                              <span class="font-semibold" style={{ color: textColor() }}>
                                                {remainingPct()}%
                                              </span>
                                              <Show when={resetLabel()}>
                                                {(txt) => (
                                                  <span class="text-v2-text-text-faint"> · {txt()}</span>
                                                )}
                                              </Show>
                                            </span>
                                          </div>
                                          <div class="h-1.5 w-full overflow-hidden rounded-full bg-v2-background-bg-layer-02">
                                            <div
                                              class="miao-bar-grow h-full rounded-full"
                                              style={{
                                                width: `${Math.max(remainingPct() > 0 ? 3 : 0, remainingPct())}%`,
                                                background: barColor(),
                                              }}
                                            />
                                          </div>
                                        </div>
                                      )
                                    }}
                                  </For>
                                </div>
                              </div>
                            )}
                          </For>

                          <Show when={props.acpPlanQuota?.description}>
                            {(note) => (
                              <p
                                class="text-[10px] leading-relaxed text-v2-text-text-faint"
                                title={note()}
                              >
                                {desktop.isZh()
                                  ? "同组模型共享 5 小时与每周额度，按 token 成本比例消耗，不扣除 Miao 余额。"
                                  : note()}
                              </p>
                            )}
                          </Show>
                        </div>
                      </Show>
                    </div>
                  </Show>
                )}
              </Show>

              {/* 2b. External ACP Session Usage & Model Card (replaces native miao-cn session spend card while viewing an external ACP session) */}
              <Show when={props.acpSession}>
                {(acpSession) => (
                  <div class="rounded-2xl border border-v2-border-border-muted/75 bg-v2-background-bg-base p-3.5">
                    <div class="flex items-start justify-between gap-2">
                      <div class="flex min-w-0 items-center gap-1.5">
                        <TerminalIcon class="size-3.5 shrink-0 miao-accent-text opacity-85" />
                        <span class="miao-kicker truncate text-v2-text-text-faint">
                          {desktop.isZh() ? "外部 ACP 会话用量" : "External ACP Session"}
                        </span>
                      </div>
                      <span class="miao-accent-pill shrink-0 rounded-md px-1.5 py-0.5 font-mono text-[10px]">
                        {acpSession().agentLabel}
                      </span>
                    </div>

                    <div class="mt-2.5 flex flex-col gap-1.5 rounded-xl border border-v2-border-border-muted/65 bg-v2-background-bg-deep/75 px-2.5 py-2">
                      <div class="flex items-center justify-between gap-2 text-[11px]">
                        <span class="text-v2-text-text-faint">{desktop.isZh() ? "当前模型" : "Active Model"}</span>
                        <Show when={props.acpTier || acpSession().tier}>
                          {(tier) => (
                            <span
                              class="rounded-full px-1.5 py-0.5 text-[10px] font-medium"
                              style={{ background: "rgba(16, 185, 129, 0.12)", color: "#059669" }}
                            >
                              {tier()}
                            </span>
                          )}
                        </Show>
                      </div>
                      <div class="flex items-center justify-between gap-2">
                        <div class="min-w-0 flex-1">
                          <div class="truncate text-12-medium text-v2-text-text-base">
                            {props.acpModelLabel || acpSession().model || (desktop.isZh() ? "默认模型" : "Default model")}
                          </div>
                          <Show when={props.acpThoughtLabel || acpSession().thoughtLevel}>
                            {(level) => (
                              <div class="text-[10.5px] text-v2-text-text-faint">
                                {desktop.isZh() ? `思考强度: ${level()}` : `Thinking: ${level()}`}
                              </div>
                            )}
                          </Show>
                        </div>
                        <Show when={props.onOpenAcpModelPicker}>
                          <button
                            type="button"
                            class="miao-press shrink-0 rounded-lg border miao-accent-border miao-accent-pill px-2 py-1 text-[10.5px] font-medium hover:opacity-90"
                            onClick={() => props.onOpenAcpModelPicker?.()}
                          >
                            {desktop.isZh() ? "切换模型" : "Switch Model"}
                          </button>
                        </Show>
                      </div>
                      <div class="text-[10.5px] text-v2-text-text-faint">
                        {desktop.isZh()
                          ? "复用本机官方 CLI 订阅额度，不消耗 Miao 账户余额"
                          : "Uses your local official CLI subscription; does not consume Miao balance."}
                      </div>
                    </div>

                    <div class="mt-2.5 grid grid-cols-2 gap-1.5">
                      <div class="rounded-xl bg-v2-background-bg-deep/75 px-2.5 py-2">
                        <div class="flex items-center gap-1.5 text-[11px] text-v2-text-text-faint">
                          <RepeatIcon class="size-3 shrink-0 text-v2-text-text-faint" />
                          <span>{desktop.isZh() ? "轮次" : "Turns"}</span>
                        </div>
                        <div class="mt-0.5 font-mono text-[13px] font-medium text-v2-text-text-base">
                          {acpUsageSummary().turns.toLocaleString()}
                        </div>
                      </div>
                      <div class="rounded-xl bg-v2-background-bg-deep/75 px-2.5 py-2">
                        <div class="flex items-center gap-1.5 text-[11px] text-v2-text-text-faint">
                          <WrenchIcon class="size-3 shrink-0 text-v2-text-text-faint" />
                          <span>{desktop.isZh() ? "工具调用" : "Tools"}</span>
                        </div>
                        <div class="mt-0.5 font-mono text-[13px] font-medium text-v2-text-text-base">
                          {acpUsageSummary().toolCalls.toLocaleString()}
                        </div>
                      </div>
                      <Show when={acpUsageSummary().inputTokens > 0}>
                        <div class="rounded-xl bg-v2-background-bg-deep/75 px-2.5 py-2">
                          <div class="flex items-center gap-1.5 text-[11px] text-v2-text-text-faint">
                            <ArrowDownLeftIcon class="size-3 shrink-0 text-v2-text-text-faint" />
                            <span>{desktop.isZh() ? "输入" : "Input"}</span>
                          </div>
                          <div class="mt-0.5 font-mono text-[13px] font-medium text-v2-text-text-base">
                            {compactTokens(acpUsageSummary().inputTokens)}
                          </div>
                        </div>
                      </Show>
                      <Show when={acpUsageSummary().outputTokens > 0}>
                        <div class="rounded-xl bg-v2-background-bg-deep/75 px-2.5 py-2">
                          <div class="flex items-center gap-1.5 text-[11px] text-v2-text-text-faint">
                            <ArrowUpRightIcon class="size-3 shrink-0 text-v2-text-text-faint" />
                            <span>{desktop.isZh() ? "输出" : "Output"}</span>
                          </div>
                          <div class="mt-0.5 font-mono text-[13px] font-medium text-v2-text-text-base">
                            {compactTokens(acpUsageSummary().outputTokens)}
                          </div>
                        </div>
                      </Show>
                      <Show when={acpUsageSummary().thoughtTokens > 0}>
                        <div class="rounded-xl bg-v2-background-bg-deep/75 px-2.5 py-2">
                          <div class="flex items-center gap-1.5 text-[11px] text-v2-text-text-faint">
                            <BrainIcon class="size-3 shrink-0 text-v2-text-text-faint" />
                            <span>{desktop.isZh() ? "推理" : "Thinking"}</span>
                          </div>
                          <div class="mt-0.5 font-mono text-[13px] font-medium text-v2-text-text-base">
                            {compactTokens(acpUsageSummary().thoughtTokens)}
                          </div>
                        </div>
                      </Show>
                      <Show when={acpUsageSummary().cachedReadTokens > 0}>
                        <div class="rounded-xl bg-v2-background-bg-deep/75 px-2.5 py-2">
                          <div class="flex items-center gap-1.5 text-[11px] text-v2-text-text-faint">
                            <ZapIcon class="size-3 shrink-0 miao-accent-text opacity-80" />
                            <span>{desktop.isZh() ? "缓存读取" : "Cache Read"}</span>
                          </div>
                          <div class="mt-0.5 font-mono text-[13px] font-medium text-v2-text-text-base">
                            {compactTokens(acpUsageSummary().cachedReadTokens)}
                          </div>
                        </div>
                      </Show>
                    </div>

                    <Show when={acpUsageSummary().byModel.length > 0}>
                      <div class="mt-3 flex flex-col gap-1 border-t border-v2-border-border-muted/60 pt-2.5">
                        <div class="miao-kicker text-[10.5px] text-v2-text-text-faint">
                          {desktop.isZh() ? "本会话模型分布" : "Models Used"}
                        </div>
                        <For each={acpUsageSummary().byModel}>
                          {(entry) => (
                            <div class="flex items-center justify-between gap-2 rounded-lg bg-v2-background-bg-deep/65 px-2 py-1 text-[11px]">
                              <span class="truncate font-mono text-v2-text-text-base">{entry.model}</span>
                              <span class="shrink-0 font-mono text-v2-text-text-faint">
                                {entry.turns} {desktop.isZh() ? "轮" : "t"}
                                {entry.tokens > 0 ? ` · ${compactTokens(entry.tokens)} tok` : ""}
                              </span>
                            </div>
                          )}
                        </For>
                      </div>
                    </Show>
                  </div>
                )}
              </Show>

              {/* 2. Plan Quota Card (shown at top for subscription plan models, or on landing when no model is bound) */}
              <Show when={!props.acpSession && showPlanQuotaCard()}>
                <div class="rounded-2xl border border-v2-border-border-muted/75 bg-v2-background-bg-base p-3.5">
                  <div class="flex items-center justify-between gap-2">
                    <div class="flex items-center gap-1.5">
                      <ProviderIcon provider={activeProviderId()} class="size-3.5 shrink-0 miao-accent-text opacity-85" />
                      <span class="miao-kicker text-v2-text-text-faint">{desktop.t("inspector.quota")}</span>
                    </div>
                    <Show when={activeProviderId()}>
                      <span class="rounded-md bg-v2-background-bg-layer-01 px-1.5 py-0.5 font-mono text-[11px] text-v2-text-text-muted">
                        {desktop.t("inspector.planTag")}
                      </span>
                    </Show>
                  </div>
                  <Show
                    when={matchingQuotaProviders().length > 0}
                    fallback={
                      <p class="mt-2 text-11-regular text-v2-text-text-faint">
                        {props.quota?.pending ? desktop.t("inspector.quotaLoading") : desktop.t("inspector.quotaUnavailable")}
                      </p>
                    }
                  >
                    <div class="mt-2.5 flex flex-col gap-3">
                      <For each={matchingQuotaProviders()}>
                        {(provider) => (
                          <div class="flex flex-col gap-1.5">
                            <div class="flex items-center justify-between gap-2 text-11-medium text-v2-text-text-base">
                              <span class="truncate font-mono">{formatQuotaProviderTitle(provider)}</span>
                              <Show when={provider.plan}>
                                <span class="shrink-0 rounded-md bg-v2-background-bg-layer-01 px-1.5 py-0.5 font-mono text-[11px] text-v2-text-text-muted">
                                  {provider.plan}
                                </span>
                              </Show>
                            </div>
                            <For each={provider.windows ?? []}>
                              {(win) => {
                                const pct = () => Math.max(0, Math.min(100, win.percent ?? 0))
                                const amountText = () => formatQuotaAmount(win)
                                const resetText = () => formatResetCountdown(win.resets_at_ms, desktop.isZh())
                                const exhausted = () => win.status === "exhausted" || pct() >= 100
                                const warning = () => !exhausted() && (win.status === "warning" || pct() >= 80)
                                return (
                                  <div class="flex flex-col gap-1">
                                    <div class="flex items-center justify-between gap-2 text-[11px] text-v2-text-text-faint">
                                      <span class="truncate">{win.label ?? "Quota"}</span>
                                      <span class="shrink-0 font-mono">
                                        {pct().toFixed(0)}%
                                        <Show when={amountText()}> · {amountText()}</Show>
                                        <Show when={resetText()}> · {resetText()}</Show>
                                      </span>
                                    </div>
                                    <div class="h-1.5 w-full overflow-hidden rounded-full bg-v2-background-bg-layer-02">
                                      <div
                                        class="miao-bar-grow h-full rounded-full"
                                        classList={{
                                          "bg-v2-text-text-base": exhausted(),
                                          "miao-accent-bg-soft": warning(),
                                          "miao-accent-bg": !exhausted() && !warning(),
                                        }}
                                        style={{ width: `${pct()}%` }}
                                      />
                                    </div>
                                  </div>
                                )
                              }}
                            </For>
                          </div>
                        )}
                      </For>
                    </div>
                  </Show>
                </div>
              </Show>

              {/* 3. Session Billing & Balance (API mode) OR Session Usage (Plan mode) */}
              <Show when={!props.acpSession}>
              <div class="rounded-2xl border border-v2-border-border-muted/75 bg-v2-background-bg-base p-3.5">
                <div class="flex items-start justify-between gap-2">
                  <div class="flex min-w-0 items-center gap-1.5">
                    <Show
                      when={isPlanProvider()}
                      fallback={<CoinsIcon class="size-3.5 shrink-0 text-v2-text-text-muted" />}
                    >
                      <ZapIcon class="size-3.5 shrink-0 miao-accent-text opacity-85" />
                    </Show>
                    <span class="miao-kicker text-v2-text-text-faint">
                      {isPlanProvider() ? desktop.t("inspector.sessionUsage") : desktop.t("inspector.sessionSpend")}
                    </span>
                    <Show when={!isPlanProvider() && activeProviderId()}>
                      {(providerId) => (
                        <span class="truncate rounded-md bg-v2-background-bg-layer-01 px-1.5 py-0.5 font-mono text-[11px] text-v2-text-text-muted">
                          {providerId()}
                        </span>
                      )}
                    </Show>
                  </div>
                  <Show when={!isPlanProvider() && sessionBilling().costs.length > 0}>
                    <div class="flex flex-col items-end font-mono">
                      <div class="flex items-center gap-1.5 text-[15px] font-semibold tracking-tight text-v2-text-text-base">
                        <For each={sessionBilling().costs}>
                          {(item) => <span>{formatMoney(item.amount, item.currency)}</span>}
                        </For>
                      </div>
                      <Show when={sessionBilling().pricedTurns > 0 && sessionBilling().costs.length === 1}>
                        <span class="text-[11px] text-v2-text-text-faint">
                          {desktop.t("inspector.avgPerTurn", {
                            amount: formatMoney(
                              sessionBilling().costs[0].amount / sessionBilling().pricedTurns,
                              sessionBilling().costs[0].currency,
                            ),
                          })}
                        </span>
                      </Show>
                    </div>
                  </Show>
                </div>

                {/* Account Balance (API providers only) */}
                <Show when={!isPlanProvider() && activeProviderId()}>
                  <Show
                    when={matchingBalanceProviders().length > 0}
                    fallback={
                      <Show when={!sessionBilling().budget?.limit}>
                        <div class="mt-2 flex items-center justify-between gap-2 rounded-xl bg-v2-background-bg-deep/70 px-2.5 py-1.5 text-[11.5px] text-v2-text-text-faint">
                          <span class="inline-flex shrink-0 items-center gap-1.5">
                            <WalletIcon class="size-3.5 shrink-0" />
                            <span>{desktop.t("inspector.accountBalance")}</span>
                          </span>
                          <span class="truncate text-right">{desktop.t("inspector.balanceUnavailable")}</span>
                        </div>
                      </Show>
                    }
                  >
                    <div class="mt-2.5 flex flex-col gap-1.5 rounded-xl border border-v2-border-border-muted/60 bg-v2-background-bg-deep/75 px-2.5 py-2">
                      <div class="flex items-center justify-between gap-2 text-[11px] text-v2-text-text-faint">
                        <span class="inline-flex items-center gap-1.5">
                          <WalletIcon class="size-3.5 shrink-0 miao-accent-text opacity-85" />
                          <span>{desktop.t("inspector.accountBalance")}</span>
                        </span>
                        <span class="font-mono">{desktop.t("inspector.apiTag")}</span>
                      </div>
                      <For each={matchingBalanceProviders()}>
                        {(row) => (
                          <div class="flex flex-col gap-1">
                            <Show when={row.label && row.label !== "default"}>
                              <div class="font-mono text-[11px] text-v2-text-text-muted">{row.label}</div>
                            </Show>
                            <For each={row.balances ?? []}>
                              {(bal) => (
                                <div class="flex items-baseline justify-between gap-2 font-mono">
                                  <span class="text-[15px] font-semibold tracking-tight text-v2-text-text-base">
                                    {formatMoney(bal.amount ?? 0, bal.currency ?? "USD")}
                                  </span>
                                  <div class="flex flex-wrap items-center justify-end gap-1.5 text-[11px] text-v2-text-text-faint">
                                    <Show when={typeof bal.topped_up === "number" && bal.topped_up > 0}>
                                      <span>
                                        {desktop.t("inspector.balanceToppedUp")} {formatMoney(bal.topped_up!, bal.currency ?? "USD")}
                                      </span>
                                    </Show>
                                    <Show when={typeof bal.granted === "number" && bal.granted > 0}>
                                      <span>
                                        {desktop.t("inspector.balanceGranted")} {formatMoney(bal.granted!, bal.currency ?? "USD")}
                                      </span>
                                    </Show>
                                    <Show when={typeof bal.used === "number" && typeof bal.total === "number"}>
                                      <span>
                                        {desktop.t("inspector.balanceUsed")} {formatMoney(bal.used!, bal.currency ?? "USD")} / {formatMoney(bal.total!, bal.currency ?? "USD")}
                                      </span>
                                    </Show>
                                  </div>
                                </div>
                              )}
                            </For>
                          </div>
                        )}
                      </For>
                    </div>
                  </Show>
                </Show>

                {/* Billing status badge (API pay-per-use mode only) */}
                <Show when={!isPlanProvider() && sessionBilling().turns > 0}>
                  <div class="mt-2 flex flex-wrap items-center justify-between gap-2 rounded-xl bg-v2-background-bg-deep/80 px-2.5 py-1.5 text-[11px]">
                    <span class="text-v2-text-text-muted">
                      <Show
                        when={sessionBilling().pricedTurns > 0}
                        fallback={desktop.t("inspector.billingUnpriced")}
                      >
                        {sessionBilling().unpricedTurns > 0
                          ? desktop.t("inspector.billingPartial", {
                              priced: sessionBilling().pricedTurns,
                              unpriced: sessionBilling().unpricedTurns,
                            })
                          : desktop.t("inspector.billingPriced", { count: sessionBilling().pricedTurns })}
                      </Show>
                    </span>
                    <Show when={sessionBilling().unpricedTurns > 0}>
                      <button
                        type="button"
                        class="miao-press miao-accent-text text-[11px] font-medium hover:underline"
                        title={desktop.t("inspector.billingUnpricedHint")}
                        onClick={props.onOpenConfigDir}
                      >
                        {desktop.t("inspector.configurePricing")}
                      </button>
                    </Show>
                  </div>
                </Show>

                {/* Session Budget Guard (local spend cap with warning + switch-model shortcut) */}
                <Show when={!isPlanProvider()}>
                  <div class="mt-2.5 flex flex-col gap-1.5 rounded-xl border border-v2-border-border-muted/65 bg-v2-background-bg-deep/65 px-2.5 py-2">
                    <div class="flex items-center justify-between gap-2 text-[11px]">
                      <span class="font-medium text-v2-text-text-muted">{desktop.t("budgetGuard.title")}</span>
                      <div class="flex items-center gap-1.5">
                        <Show
                          when={budgetEditing()}
                          fallback={
                            <>
                              <button
                                type="button"
                                class="miao-press rounded-md border border-v2-border-border-muted px-1.5 py-0.5 font-mono text-[10.5px] text-v2-text-text-base hover:bg-v2-background-bg-layer-01"
                                onClick={() => {
                                  setBudgetDraft(String(budgetGuard().limit))
                                  setBudgetEditing(true)
                                }}
                              >
                                {budgetGuard().enabled
                                  ? formatMoney(budgetGuard().limit, budgetGuard().currency)
                                  : desktop.t("budgetGuard.setLimit")}
                              </button>
                              <button
                                type="button"
                                class="miao-press rounded-full px-1.5 py-0.5 text-[10px] font-medium"
                                classList={{
                                  "miao-accent-pill": budgetGuard().enabled,
                                  "bg-v2-background-bg-layer-02 text-v2-text-text-faint": !budgetGuard().enabled,
                                }}
                                onClick={() =>
                                  updateBudgetGuard({
                                    ...budgetGuard(),
                                    currency: defaultBudgetCurrency(),
                                    enabled: !budgetGuard().enabled,
                                  })
                                }
                              >
                                {budgetGuard().enabled ? "ON" : desktop.t("budgetGuard.off")}
                              </button>
                            </>
                          }
                        >
                          <input
                            type="number"
                            min="0.1"
                            step="0.5"
                            class="w-16 rounded-md border border-v2-border-border-strong bg-v2-background-bg-base px-1.5 py-0.5 font-mono text-[11px] outline-none"
                            value={budgetDraft()}
                            onInput={(event) => setBudgetDraft(event.currentTarget.value)}
                            onKeyDown={(event) => {
                              if (event.key === "Enter") {
                                const num = Number(budgetDraft())
                                if (Number.isFinite(num) && num > 0) {
                                  updateBudgetGuard({
                                    enabled: true,
                                    limit: num,
                                    currency: defaultBudgetCurrency(),
                                  })
                                }
                                setBudgetEditing(false)
                              } else if (event.key === "Escape") {
                                setBudgetEditing(false)
                              }
                            }}
                          />
                          <button
                            type="button"
                            class="miao-press rounded-md miao-accent-bg px-1.5 py-0.5 text-[10px] font-medium text-white"
                            onClick={() => {
                              const num = Number(budgetDraft())
                              if (Number.isFinite(num) && num > 0) {
                                updateBudgetGuard({
                                  enabled: true,
                                  limit: num,
                                  currency: defaultBudgetCurrency(),
                                })
                              }
                              setBudgetEditing(false)
                            }}
                          >
                            OK
                          </button>
                        </Show>
                      </div>
                    </div>
                    <Show when={budgetGuard().enabled}>
                      <div class="flex flex-col gap-1">
                        <div class="flex items-center justify-between font-mono text-[10.5px] text-v2-text-text-faint">
                          <span>
                            {formatMoney(sessionSpentInGuardCurrency(), budgetGuard().currency)} /{" "}
                            {formatMoney(budgetGuard().limit, budgetGuard().currency)}
                          </span>
                          <span>{budgetEval().percent}%</span>
                        </div>
                        <div class="h-1.5 w-full overflow-hidden rounded-full bg-v2-background-bg-layer-02">
                          <div
                            class="miao-bar-grow h-full rounded-full"
                            classList={{
                              "miao-accent-bg opacity-80": budgetEval().status === "ok",
                              "bg-amber-500": budgetEval().status === "warn",
                              "bg-red-500": budgetEval().status === "exceeded",
                            }}
                            style={{ width: `${Math.max(2, budgetEval().percent)}%` }}
                          />
                        </div>
                        <Show when={budgetEval().status === "warn" || budgetEval().status === "exceeded"}>
                          <div class="mt-0.5 flex items-center justify-between gap-2 text-[10.5px]">
                            <span class="font-medium miao-rust-text">
                              {budgetEval().status === "exceeded"
                                ? desktop.t("budgetGuard.exceeded")
                                : desktop.t("budgetGuard.warn", { pct: budgetEval().percent })}
                            </span>
                            <Show when={props.onOpenModelPicker}>
                              <button
                                type="button"
                                class="miao-press shrink-0 rounded-md miao-accent-pill px-1.5 py-0.5 text-[10px] font-medium"
                                onClick={() => props.onOpenModelPicker?.()}
                              >
                                {desktop.t("budgetGuard.switchModel")}
                              </button>
                            </Show>
                          </div>
                        </Show>
                      </div>
                    </Show>
                  </div>
                </Show>

                {/* Budget bar when configured (API mode) */}
                <Show when={!isPlanProvider() && sessionBilling().budget?.limit}>
                  {(limit) => {
                    const remaining = () => sessionBilling().budget?.remaining ?? 0
                    const cur = () => sessionBilling().budget?.currency ?? "USD"
                    const usedPct = () => Math.min(100, Math.max(0, ((limit() - remaining()) / Math.max(0.0001, limit())) * 100))
                    return (
                      <div class="mt-2.5 flex flex-col gap-1">
                        <div class="flex items-center justify-between font-mono text-[11px] text-v2-text-text-muted">
                          <span>{desktop.t("inspector.budgetRemaining")}</span>
                          <span>
                            {formatMoney(remaining(), cur())} / {formatMoney(limit(), cur())}
                          </span>
                        </div>
                        <div class="h-1.5 w-full overflow-hidden rounded-full bg-v2-background-bg-layer-02">
                          <div class="miao-bar-grow miao-accent-bg h-full rounded-full" style={{ width: `${usedPct()}%` }} />
                        </div>
                      </div>
                    )
                  }}
                </Show>

                <Show
                  when={sessionMetrics().length > 0}
                  fallback={
                    <p class="mt-2 text-11-regular text-v2-text-text-faint">{desktop.t("inspector.noUsage")}</p>
                  }
                >
                  <div class="mt-2.5 grid grid-cols-2 gap-1.5">
                    <For each={sessionMetrics()}>
                      {(item) => (
                        <div class="rounded-xl bg-v2-background-bg-deep/75 px-2.5 py-2">
                          <div class="flex items-center gap-1.5 text-[11px] text-v2-text-text-faint">
                            {metricIcon(item.kind)}
                            <span>{item.label}</span>
                          </div>
                          <div class="mt-0.5 font-mono text-[13px] font-medium text-v2-text-text-base">{item.value}</div>
                        </div>
                      )}
                    </For>
                  </div>
                </Show>
              </div>
              </Show>

              {/* 4. 24h Billing & Activity Strip */}
              <div class="rounded-2xl border border-v2-border-border-muted/75 bg-v2-background-bg-base p-3.5">
                <div class="flex items-start justify-between gap-2">
                  <div class="flex items-center gap-1.5">
                    <BarChartIcon class="size-3.5 shrink-0 text-v2-text-text-muted" />
                    <span class="miao-kicker text-v2-text-text-faint">
                      {isPlanProvider() ? desktop.t("inspector.dailyUsage") : desktop.t("inspector.dailySpend")}
                    </span>
                    <button
                      type="button"
                      class="miao-press miao-accent-pill ml-1 inline-flex items-center gap-1 rounded-md px-1.5 py-0.5 text-[10.5px] font-medium hover:opacity-90"
                      onClick={() => {
                        setSavingsNotice(undefined)
                        setSavingsModalOpen(true)
                      }}
                    >
                      <SparklesIcon class="size-2.5 shrink-0" />
                      <span>{desktop.t("savingsCard.button")}</span>
                    </button>
                  </div>
                  <Show when={!isPlanProvider()}>
                    <Show
                      when={dailyCurrencyTotals().length > 0}
                      fallback={
                        <Show when={(props.hourlyUsage?.totals?.turns ?? 0) > 0}>
                          <span class="rounded bg-v2-background-bg-layer-01 px-1.5 py-0.5 font-mono text-[11px] text-v2-text-text-faint">
                            {desktop.t("inspector.unpricedTag")}
                          </span>
                        </Show>
                      }
                    >
                      <div class="flex flex-col items-end font-mono">
                        <div class="flex flex-wrap items-center justify-end gap-1.5 text-[14px] font-semibold tracking-tight text-v2-text-text-base">
                          <For each={dailyCurrencyTotals()}>
                            {(entry) => <span>{formatMoney(entry.spent, entry.currency)}</span>}
                          </For>
                        </div>
                        <Show when={dailyCurrencyTotals().some((entry) => entry.saved > 0)}>
                          <div class="flex items-center gap-1.5 text-[11px] miao-accent-text">
                            <span>{desktop.t("inspector.cacheSaved")}</span>
                            <For each={dailyCurrencyTotals().filter((entry) => entry.saved > 0)}>
                              {(entry) => <span>-{formatMoney(entry.saved, entry.currency)}</span>}
                            </For>
                          </div>
                        </Show>
                      </div>
                    </Show>
                  </Show>
                </div>

                <Show
                  when={(props.hourlyUsage?.totals?.turns ?? 0) > 0 || dailyProviders().length > 0}
                  fallback={
                    <p class="mt-2 text-11-regular text-v2-text-text-faint">{desktop.t("inspector.noDailyUsage")}</p>
                  }
                >
                  {/* 24-hour Mini Bar Strip */}
                  <Show when={hourlyBuckets().length > 0}>
                    <div class="mt-3 flex h-11 items-end gap-[2.5px]">
                      <For each={hourlyBuckets()}>
                        {(bucket) => (
                          <div
                            class="miao-bar-grow flex-1 rounded-t-xs hover:opacity-100"
                            classList={{
                              "miao-accent-bg opacity-95": bucket.tokens > 0 && bucket.isCurrentHour,
                              "bg-v2-text-text-base opacity-80": bucket.tokens > 0 && !bucket.isCurrentHour && bucket.isPeak,
                              "miao-accent-bg opacity-45": bucket.tokens > 0 && !bucket.isCurrentHour && !bucket.isPeak,
                              "bg-v2-background-bg-layer-02 opacity-70": bucket.tokens === 0,
                            }}
                            style={{ height: `${bucket.pct}%` }}
                            title={`${bucket.hour} · ${compactTokens(bucket.tokens)} tok · ${bucket.turns} ${desktop.isZh() ? "轮" : "turns"}${!isPlanProvider() && bucket.costUsd > 0 ? ` · ${formatMoney(bucket.costUsd)}` : ""}`}
                          />
                        )}
                      </For>
                    </div>
                  </Show>

                  {/* Totals Row */}
                  <div class="mt-2.5 flex flex-wrap items-center gap-x-3 gap-y-1 font-mono text-[11px] text-v2-text-text-faint">
                    <span>
                      {props.hourlyUsage?.totals?.turns ?? 0} {desktop.isZh() ? "轮" : "turns"}
                    </span>
                    <span>{compactTokens(props.hourlyUsage?.totals?.tokens ?? 0)} tok</span>
                    <Show when={typeof props.hourlyUsage?.totals?.cache_hit_ratio === "number"}>
                      <span class="miao-accent-text font-medium">
                        {desktop.t("inspector.cacheHit")} {Math.round(props.hourlyUsage!.totals!.cache_hit_ratio! * 100)}%
                      </span>
                    </Show>
                  </div>

                  {/* Provider Billing Breakdown (API mode only) */}
                  <Show when={!isPlanProvider() && activeDailyProviders().length > 0}>
                    <div class="mt-3 flex flex-col gap-1.5 border-t border-v2-border-border-muted/60 pt-2.5">
                      <div class="miao-kicker text-[11px] text-v2-text-text-faint">{desktop.t("inspector.byProvider")}</div>
                      <For each={activeDailyProviders()}>
                        {(row) => (
                          <div class="flex items-center justify-between gap-2 rounded-lg bg-v2-background-bg-deep/65 px-2.5 py-1.5 text-11-regular">
                            <div class="min-w-0">
                              <span class="truncate font-medium text-v2-text-text-base">{row.provider}</span>
                              <Show when={row.ratedTurns > 0}>
                                <span class="ml-1.5 font-mono text-[11px] text-v2-text-text-faint">
                                  {row.ratedTurns}{desktop.isZh() ? "轮" : "t"}
                                </span>
                              </Show>
                            </div>
                            <div class="flex shrink-0 items-center gap-2 font-mono">
                              <span class="font-medium text-v2-text-text-base">{formatMoney(row.cost, row.currency)}</span>
                              <Show when={row.saved > 0}>
                                <span class="miao-accent-pill rounded px-1 py-0.5 text-[11px]">
                                  -{formatMoney(row.saved, row.currency)}
                                </span>
                              </Show>
                            </div>
                          </div>
                        )}
                      </For>
                    </div>
                  </Show>

                  {/* Per-Model Usage & Billing Table */}
                  <Show when={activeDailyModels().length > 0}>
                    <div class="mt-3 flex flex-col gap-1.5 border-t border-v2-border-border-muted/60 pt-2.5">
                      <div class="miao-kicker text-[11px] text-v2-text-text-faint">
                        {isPlanProvider() ? desktop.t("inspector.byModelUsage") : desktop.t("inspector.byModel")}
                      </div>
                      <For each={activeDailyModels()}>
                        {(m) => (
                          <div class="flex items-center justify-between gap-2 rounded-lg px-1.5 py-1 text-11-regular transition-colors hover:bg-v2-background-bg-deep/70">
                            <div class="min-w-0 flex-1">
                              <div class="truncate font-mono text-11-medium text-v2-text-text-base" title={m.name}>
                                {m.name}
                              </div>
                              <div class="flex items-center gap-1.5 font-mono text-[11px] text-v2-text-text-faint">
                                <span>{compactTokens(m.tokens)} tok</span>
                                <Show when={m.hitPct !== undefined}>
                                  <span>· {m.hitPct}% cache</span>
                                </Show>
                              </div>
                            </div>
                            <Show when={!isPlanProvider()}>
                              <span
                                class="shrink-0 font-mono text-[11px]"
                                classList={{
                                  "font-medium text-v2-text-text-base": m.costAmount > 0,
                                  "text-v2-text-text-faint": m.costAmount <= 0,
                                }}
                              >
                                {m.costAmount > 0 ? formatMoney(m.costAmount, m.currency) : desktop.t("inspector.unpricedTag")}
                              </span>
                            </Show>
                          </div>
                        )}
                      </For>
                    </div>
                  </Show>
                </Show>
              </div>

              {/* 4. Cross-Agent Usage & miao Savings Comparison */}
              <div
                class="rounded-2xl border border-v2-border-border-muted/75 bg-v2-background-bg-base p-3.5"
                onMouseEnter={loadExternalSyncSummary}
              >
                <div class="flex items-center justify-between gap-2">
                  <div class="flex min-w-0 items-center gap-1.5">
                    <SparklesIcon class="size-3.5 shrink-0 miao-accent-text" />
                    <span class="miao-kicker truncate text-v2-text-text-faint">
                      {desktop.t("savingsCompare.title")}
                    </span>
                  </div>
                  <Show when={props.onOpenExternalSyncSettings}>
                    <button
                      type="button"
                      class="miao-press shrink-0 rounded-md px-1.5 py-0.5 text-[10.5px] font-medium miao-accent-text hover:bg-v2-background-bg-layer-01"
                      onClick={() => props.onOpenExternalSyncSettings?.()}
                    >
                      {desktop.t("savingsCompare.manage")}
                    </button>
                  </Show>
                </div>

                <div class="mt-2.5 rounded-xl border border-emerald-500/30 bg-emerald-500/8 px-2.5 py-2">
                  <div class="flex items-center justify-between gap-2 text-[11px]">
                    <span class="font-medium text-v2-text-text-base">{desktop.t("savingsCompare.miaoRow")}</span>
                    <Show when={crossAgentSavings().estimatedInputSavingsPct > 0}>
                      <span class="rounded-full bg-emerald-500/15 px-1.5 py-0.5 font-mono text-[10px] font-medium text-emerald-700 dark:text-emerald-300">
                        -{crossAgentSavings().estimatedInputSavingsPct}%
                      </span>
                    </Show>
                  </div>
                  <div class="mt-1 font-mono text-[10.5px] text-v2-text-text-muted">
                    {desktop.t("savingsCompare.miaoStats", {
                      turns: crossAgentSavings().miaoTurns,
                      tokens: compactTokens(crossAgentSavings().miaoTotalTokens),
                      hit:
                        crossAgentSavings().cacheHitRatio !== undefined
                          ? `${Math.round(crossAgentSavings().cacheHitRatio! * 100)}%`
                          : "—",
                    })}
                  </div>
                  <Show when={crossAgentSavings().estimatedInputSavingsPct > 0}>
                    <div class="mt-1 text-[10px] text-emerald-700 dark:text-emerald-300">
                      {desktop.t("savingsCompare.cacheSavings", {
                        pct: crossAgentSavings().estimatedInputSavingsPct,
                      })}
                    </div>
                  </Show>
                </div>

                <div class="mt-2.5 flex flex-col gap-1">
                  <div class="flex items-center justify-between text-[10.5px] text-v2-text-text-faint">
                    <span>{desktop.t("savingsCompare.externalHeading")}</span>
                    <Show when={!externalSyncLoaded() && props.onExternalSyncStatus}>
                      <button
                        type="button"
                        class="miao-press font-mono text-[10px] text-v2-text-text-muted hover:text-v2-text-text-base"
                        onClick={loadExternalSyncSummary}
                      >
                        ↻
                      </button>
                    </Show>
                  </div>
                  <Show
                    when={crossAgentSavings().externalSources.some((src) => src.detected || src.syncedCount > 0)}
                    fallback={
                      <p class="text-[10.5px] leading-relaxed text-v2-text-text-faint">
                        {desktop.t("savingsCompare.externalEmpty")}
                      </p>
                    }
                  >
                    <For each={crossAgentSavings().externalSources.filter((src) => src.detected || src.syncedCount > 0)}>
                      {(src) => (
                        <div class="flex items-center justify-between gap-2 rounded-lg bg-v2-background-bg-deep/70 px-2 py-1 text-[10.5px]">
                          <span class="truncate font-medium text-v2-text-text-base">{src.label}</span>
                          <span class="shrink-0 font-mono text-[10px] text-v2-text-text-faint">
                            {desktop.t("savingsCompare.externalSessions", {
                              synced: src.syncedCount,
                              total: src.sessionCount,
                            })}
                          </span>
                        </div>
                      )}
                    </For>
                  </Show>
                </div>
              </div>

              {/* 4. miao Cloud Sync & Optional Account Card */}
              <div class="rounded-2xl border border-v2-border-border-muted/75 bg-v2-background-bg-base p-3.5">
                <div class="flex items-center justify-between gap-2">
                  <div class="flex min-w-0 items-center gap-1.5">
                    <LayersIcon class="size-3.5 shrink-0 text-v2-text-text-muted" />
                    <span class="miao-kicker text-v2-text-text-faint">{desktop.t("wallet.cardTitle")}</span>
                    <Show when={props.miaoWallet?.connected && props.miaoWallet.user_name}>
                      {(userName) => (
                        <span class="truncate rounded-md bg-v2-background-bg-layer-01 px-1.5 py-0.5 font-mono text-[10.5px] text-v2-text-text-muted">
                          {userName()}
                        </span>
                      )}
                    </Show>
                  </div>
                  <Show when={props.miaoWallet?.connected && props.onSyncMiaoWallet}>
                    <button
                      type="button"
                      disabled={props.miaoWalletBusy}
                      class="miao-press inline-flex size-6 items-center justify-center rounded-md text-v2-text-text-faint hover:bg-v2-background-bg-layer-01 hover:text-v2-text-text-base disabled:opacity-40"
                      title={desktop.t("providers.miaoWalletSync")}
                      onClick={() => void props.onSyncMiaoWallet?.()}
                    >
                      <RefreshIcon class={`size-3 ${props.miaoWalletBusy ? "animate-spin" : ""}`} />
                    </button>
                  </Show>
                </div>

                {/* Cloud Sync Status Strip */}
                <div class="mt-2.5 flex items-center justify-between gap-2 rounded-xl border border-v2-border-border-muted/65 bg-v2-background-bg-deep/65 px-2.5 py-2">
                  <span class="text-[11px] font-medium text-v2-text-text-base">{desktop.t("cloud.syncLabel")}</span>
                  <span class="miao-accent-pill shrink-0 rounded-full px-2 py-0.5 text-[10px] font-medium">
                    {desktop.t("cloud.syncBetaFree")}
                  </span>
                </div>
                <p class="mt-1.5 text-[10.5px] leading-relaxed text-v2-text-text-faint">
                  {desktop.t("cloud.syncNote")}
                </p>

                <Show
                  when={props.miaoWallet?.connected ? props.miaoWallet : undefined}
                  fallback={
                    <div class="mt-2.5 flex flex-wrap items-center gap-1.5">
                      <Show when={props.onOpenProviders}>
                        <button
                          type="button"
                          class="miao-press rounded-lg border border-v2-border-border-strong/80 bg-v2-background-bg-deep px-2.5 py-1.5 text-11-medium text-v2-text-text-base hover:bg-v2-background-bg-layer-01"
                          onClick={() => props.onOpenProviders?.()}
                        >
                          {desktop.t("providers.miaoWalletPhone")}
                        </button>
                      </Show>
                      <Show when={props.onLoginMiaoGithub}>
                        <button
                          type="button"
                          disabled={props.miaoWalletBusy}
                          class="miao-press rounded-lg border border-v2-border-border-muted bg-v2-background-bg-base px-2.5 py-1.5 text-11-medium text-v2-text-text-muted hover:bg-v2-background-bg-layer-01 hover:text-v2-text-text-base disabled:opacity-40"
                          onClick={() => void props.onLoginMiaoGithub?.()}
                        >
                          {props.miaoWalletBusy
                            ? desktop.t("providers.miaoWalletSigningIn")
                            : desktop.t("providers.miaoWalletGithub")}
                        </button>
                      </Show>
                    </div>
                  }
                >
                  {(wallet) => {
                    const summary = () => summarizeMiaoWallet(wallet(), desktop.isZh())
                    const depleted = () =>
                      summary().remaining !== undefined && (summary().remaining ?? 0) <= 1e-6
                    return (
                      <div class="mt-2.5 flex flex-col gap-2 border-t border-v2-border-border-muted/60 pt-2.5">
                        <div class="flex items-center justify-between gap-2 text-[11px]">
                          <span class="text-v2-text-text-muted">{summary().headlineLabel}</span>
                          <div class="flex items-center gap-1.5 font-mono">
                            <span
                              class="font-medium"
                              classList={{
                                "text-amber-600 dark:text-amber-400": depleted(),
                                "text-v2-text-text-base": !depleted(),
                              }}
                            >
                              {summary().headlineAmount}
                            </span>
                            <span
                              class="inline-flex shrink-0 items-center gap-1 rounded-full px-1.5 py-0.5 text-[10px] font-medium leading-none"
                              style={{
                                background: pricingWindow().isPeak ? "rgba(217, 119, 6, 0.12)" : "rgba(16, 185, 129, 0.12)",
                                color: pricingWindow().isPeak ? "#d97706" : "#059669",
                              }}
                              title={pricingWindow().tooltip}
                            >
                              {pricingWindow().badgeLabel}
                            </span>
                          </div>
                        </div>
                        <div class="flex flex-wrap items-center justify-between gap-1.5 text-[10.5px] text-v2-text-text-faint">
                          <span class="font-mono">{summary().detailText}</span>
                          <Show when={wallet().models.length > 0}>
                            <span>{desktop.t("wallet.modelsReady", { count: wallet().models.length })}</span>
                          </Show>
                        </div>
                        <Show when={depleted()}>
                          <p class="rounded-lg border border-amber-500/35 bg-amber-500/10 px-2 py-1.5 text-[10.5px] leading-relaxed text-v2-text-text-muted">
                            {desktop.t("providers.miaoWalletZeroBalanceHint")}
                          </p>
                        </Show>
                        <div class="mt-0.5 flex flex-wrap items-center gap-1.5">
                          <Show when={props.onOpenProviders}>
                            <button
                              type="button"
                              class="miao-press rounded-lg border border-v2-border-border-strong/80 bg-v2-background-bg-deep px-2.5 py-1.5 text-11-medium text-v2-text-text-base hover:bg-v2-background-bg-layer-01"
                              onClick={() => props.onOpenProviders?.()}
                            >
                              {depleted() ? desktop.t("wallet.switchAccount") : desktop.t("wallet.manageModels")}
                            </button>
                          </Show>
                          <button
                            type="button"
                            class="miao-press rounded-lg px-2.5 py-1.5 text-11-medium"
                            classList={{
                              "miao-accent-bg text-white hover:opacity-90": depleted(),
                              "border border-v2-border-border-muted bg-v2-background-bg-base text-v2-text-text-muted hover:bg-v2-background-bg-layer-01 hover:text-v2-text-text-base":
                                !depleted(),
                            }}
                            onClick={() =>
                              props.onOpenExternal?.(wallet().topup_url || "https://miao.biz/zh/account/topup/")
                            }
                          >
                            {depleted() ? desktop.t("wallet.topupNow") : desktop.t("providers.miaoWalletTopup")}
                          </button>
                        </div>
                      </div>
                    )
                  }}
                </Show>
              </div>
            </div>
          </Show>

          {/* Steps / Todos */}
          <Show when={props.tab === "plan"}>
            <Show
              when={props.acpSession}
              fallback={
                <div class="miao-tab-enter flex flex-col gap-3">
              <Show when={props.sessionState?.goal?.value?.objective}>
                {(objective) => (
                  <div class="rounded-2xl border border-v2-border-border-muted/75 bg-v2-background-bg-base p-3.5">
                    <div class="flex items-center justify-between gap-2">
                      <div class="flex items-center gap-1.5">
                        <TargetIcon class="size-3.5 shrink-0 miao-accent-text opacity-85" />
                        <span class="miao-kicker text-v2-text-text-faint">{desktop.t("inspector.goal")}</span>
                      </div>
                      <Show when={props.sessionState?.goal?.value?.status}>
                        <span class="rounded-full bg-v2-background-bg-layer-02 px-2 py-0.5 text-[11px] text-v2-text-text-muted">
                          {props.sessionState?.goal?.value?.status}
                        </span>
                      </Show>
                    </div>
                    <p class="mt-1.5 text-12-regular leading-relaxed text-v2-text-text-base">{objective()}</p>
                  </div>
                )}
              </Show>

              <Show when={props.sessionState?.plan?.value?.summary}>
                {(summary) => (
                  <div class="rounded-2xl border border-v2-border-border-muted/75 bg-v2-background-bg-base p-3.5">
                    <div class="flex items-center justify-between gap-2">
                      <div class="flex items-center gap-1.5">
                        <ListChecksIcon class="size-3.5 shrink-0 text-v2-text-text-muted" />
                        <span class="miao-kicker text-v2-text-text-faint">{desktop.t("inspector.plan")}</span>
                      </div>
                      <Show when={props.sessionState?.plan?.value?.status}>
                        <span class="rounded-full bg-v2-background-bg-layer-02 px-2 py-0.5 text-[11px] text-v2-text-text-muted">
                          {props.sessionState?.plan?.value?.status}
                        </span>
                      </Show>
                    </div>
                    <p class="mt-1.5 text-12-regular leading-relaxed text-v2-text-text-base">{summary()}</p>
                    <Show when={(props.sessionState?.plan?.value?.steps?.length ?? 0) > 0}>
                      <ol class="mt-2 list-decimal space-y-1 pl-4 text-11-regular text-v2-text-text-muted">
                        <For each={props.sessionState?.plan?.value?.steps ?? []}>
                          {(step) => <li>{step}</li>}
                        </For>
                      </ol>
                    </Show>
                  </div>
                )}
              </Show>

              <Show
                when={todos().length > 0}
                fallback={
                  <div class="flex flex-col items-center justify-center rounded-2xl border border-dashed border-v2-border-border-muted px-4 py-12 text-center">
                    <LayersIcon class="mb-2.5 size-5 text-v2-text-text-faint" />
                    <div class="text-12-medium text-v2-text-text-muted">{desktop.t("inspector.noSteps")}</div>
                    <p class="mt-1 text-11-regular leading-relaxed text-v2-text-text-faint">
                      {desktop.t("inspector.noStepsHint")}
                    </p>
                  </div>
                }
              >
                <div class="flex items-center justify-between px-0.5 text-11-medium text-v2-text-text-muted">
                  <span>{desktop.t("inspector.stepsProgress", { done: completedTodos(), total: todos().length })}</span>
                  <div class="flex items-center gap-2">
                    <Show when={props.onSendPrompt && completedTodos() < todos().length}>
                      <button
                        type="button"
                        class="miao-press rounded-md miao-accent-pill px-2 py-0.5 text-[10.5px] font-medium hover:opacity-85"
                        onClick={() => {
                          const state = deriveSessionGoalState({
                            sessionState: props.sessionState,
                            events: [],
                            todos: todos(),
                            recoveries: [],
                            isRunning: false,
                          })
                          void props.onSendPrompt?.(buildGoalResumePrompt(state, desktop.isZh()))
                        }}
                      >
                        {desktop.t("inspector.resumeSteps")}
                      </button>
                    </Show>
                    <span class="font-mono text-[11px] text-v2-text-text-faint">
                      {Math.round((completedTodos() / Math.max(1, todos().length)) * 100)}%
                    </span>
                  </div>
                </div>
                <div class="h-1.5 w-full overflow-hidden rounded-full bg-v2-background-bg-layer-02">
                  <div
                    class="miao-bar-grow miao-accent-bg h-full rounded-full"
                    style={{ width: `${Math.round((completedTodos() / Math.max(1, todos().length)) * 100)}%` }}
                  />
                </div>
                <div class="flex flex-col gap-1.5">
                  <For each={todos()}>
                    {(todo) => (
                      <div class="flex items-start gap-2.5 rounded-xl border border-v2-border-border-muted/75 bg-v2-background-bg-base px-3 py-2.5">
                        <div class="mt-0.5">{todoIcon(todo.status)}</div>
                        <div class="min-w-0 flex-1">
                          <div
                            class="text-12-regular leading-snug"
                            classList={{
                              "line-through text-v2-text-text-faint": todo.status === "completed" || todo.status === "cancelled",
                              "text-v2-text-text-base": todo.status !== "completed" && todo.status !== "cancelled",
                            }}
                          >
                            {todo.content}
                          </div>
                          <Show when={todo.priority}>
                            <span class="mt-1 inline-block rounded bg-v2-background-bg-layer-01 px-1.5 py-0.5 text-[11px] text-v2-text-text-faint">
                              {todo.priority}
                            </span>
                          </Show>
                        </div>
                      </div>
                    )}
                  </For>
                </div>
              </Show>

              {/* Multi-Worktree Orchestrator Preset Launcher */}
              <Show when={props.onSendPrompt}>
                <div class="rounded-2xl border border-v2-border-border-muted/75 bg-v2-background-bg-base p-3.5">
                  <div class="flex items-center justify-between gap-2">
                    <div class="flex items-center gap-1.5">
                      <GitBranchIcon class="size-3.5 shrink-0 miao-accent-text opacity-85" />
                      <span class="miao-kicker text-v2-text-text-faint">{desktop.t("orchestrator.title")}</span>
                    </div>
                    <button
                      type="button"
                      class="miao-press rounded-lg border miao-accent-border miao-accent-pill px-2 py-0.5 text-[10.5px] font-medium hover:opacity-90"
                      onClick={() => setOrchestratorOpen((v) => !v)}
                    >
                      {desktop.t("orchestrator.launch")}
                    </button>
                  </div>
                  <Show when={orchestratorOpen()}>
                    <div class="mt-2 flex flex-col gap-1.5">
                      <textarea
                        rows={2}
                        class="w-full resize-none rounded-xl border border-v2-border-border-muted bg-v2-background-bg-deep px-2.5 py-1.5 text-[11px] outline-none placeholder:text-v2-text-text-faint focus:border-v2-border-border-strong"
                        placeholder={desktop.t("orchestrator.placeholder")}
                        value={orchestratorGoal()}
                        onInput={(event) => setOrchestratorGoal(event.currentTarget.value)}
                      />
                      <div class="flex items-center justify-between gap-2">
                        <div class="flex items-center gap-1">
                          {([2, 3] as const).map((count) => (
                            <button
                              type="button"
                              class="miao-press rounded-md px-2 py-0.5 text-[10.5px]"
                              classList={{
                                "miao-accent-pill font-medium": orchestratorWorkers() === count,
                                "border border-v2-border-border-muted text-v2-text-text-muted": orchestratorWorkers() !== count,
                              }}
                              onClick={() => setOrchestratorWorkers(count)}
                            >
                              {desktop.t("orchestrator.workers", { count })}
                            </button>
                          ))}
                        </div>
                        <div class="flex items-center gap-1.5">
                          <button
                            type="button"
                            class="miao-press rounded-lg px-2 py-1 text-[10.5px] text-v2-text-text-muted hover:text-v2-text-text-base"
                            onClick={() => setOrchestratorOpen(false)}
                          >
                            {desktop.t("orchestrator.cancel")}
                          </button>
                          <button
                            type="button"
                            disabled={!orchestratorGoal().trim()}
                            class="miao-press rounded-lg miao-accent-bg px-2.5 py-1 text-[10.5px] font-medium text-white hover:opacity-90 disabled:opacity-40"
                            onClick={() => void submitOrchestratorPlan()}
                          >
                            {desktop.t("orchestrator.start")}
                          </button>
                        </div>
                      </div>
                    </div>
                  </Show>
                </div>
              </Show>

              <Show when={subagentCards().length > 0}>
                <div class="rounded-2xl border border-v2-border-border-muted/75 bg-v2-background-bg-base p-3.5">
                  <div class="flex flex-wrap items-center justify-between gap-2">
                    <div class="flex items-center gap-1.5">
                      <CpuIcon class="size-3.5 shrink-0 miao-accent-text opacity-85" />
                      <span class="miao-kicker text-v2-text-text-faint">
                        {desktop.t("subagent.sectionTitle", { count: subagentCards().length })}
                      </span>
                    </div>
                    <Show when={workerTreeSummary().allSettled && props.onSendPrompt}>
                      <button
                        type="button"
                        class="miao-press rounded-lg miao-accent-bg px-2 py-0.5 text-[10px] font-medium text-white hover:opacity-90"
                        onClick={() => void submitSynthesizeWorkers()}
                      >
                        {desktop.t("orchestrator.synthesize")}
                      </button>
                    </Show>
                  </div>
                  <div class="mt-1.5 flex items-center justify-between font-mono text-[10px] text-v2-text-text-faint">
                    <span>
                      {desktop.t("orchestrator.summary", {
                        running: workerTreeSummary().running,
                        stalled: workerTreeSummary().stalled,
                        idle: workerTreeSummary().idle,
                      })}
                    </span>
                    <Show when={workerTreeSummary().totalTokens > 0}>
                      <span>{compactTokens(workerTreeSummary().totalTokens)} tok</span>
                    </Show>
                  </div>
                  <div class="mt-2 flex flex-col gap-2">
                    <For each={subagentCards()}>
                      {(card) => (
                        <div class="rounded-xl border border-v2-border-border-muted/70 bg-v2-background-bg-deep/75 p-2.5">
                          <div class="flex items-start justify-between gap-2">
                            <div class="min-w-0 flex-1">
                              <div class="flex flex-wrap items-center gap-1.5">
                                <span class="truncate text-12-medium text-v2-text-text-base">{card.title}</span>
                                <Show when={card.agent}>
                                  <span class="rounded bg-v2-background-bg-layer-02 px-1.5 py-0.5 font-mono text-[10px] text-v2-text-text-muted">
                                    {card.agent}
                                  </span>
                                </Show>
                                <span
                                  class="rounded-full px-1.5 py-0.5 text-[10px]"
                                  classList={{
                                    "miao-accent-pill": card.status === "busy",
                                    "miao-rust-pill": card.status === "stalled",
                                    "bg-v2-background-bg-layer-01 text-v2-text-text-faint": card.status === "idle",
                                  }}
                                >
                                  {card.status === "busy"
                                    ? desktop.t("subagent.running")
                                    : card.status === "stalled"
                                      ? desktop.t("subagent.stalled")
                                      : desktop.t("subagent.idle")}
                                </span>
                              </div>
                              <div class="mt-1 flex flex-wrap items-center gap-2 font-mono text-[10px] text-v2-text-text-faint">
                                <Show when={card.totalTokens > 0}>
                                  <span>{compactTokens(card.totalTokens)} tok</span>
                                </Show>
                                <Show when={card.messageCount > 0}>
                                  <span>{card.messageCount} msg</span>
                                </Show>
                                <For each={card.recentTools}>
                                  {(tool) => (
                                    <span class="rounded bg-v2-background-bg-layer-01 px-1 py-0.5 text-[9.5px]">
                                      {tool.name}
                                    </span>
                                  )}
                                </For>
                              </div>
                            </div>
                            <div class="flex shrink-0 items-center gap-1">
                              <Show when={props.onOpenChildSession}>
                                <button
                                  type="button"
                                  class="miao-press rounded-lg border border-v2-border-border-muted px-2 py-1 text-[10.5px] text-v2-text-text-muted hover:bg-v2-background-bg-layer-01 hover:text-v2-text-text-base"
                                  onClick={() => props.onOpenChildSession?.(card.sessionId)}
                                >
                                  {desktop.t("subagent.inspect")}
                                </button>
                              </Show>
                              <Show when={card.status !== "idle" && props.onCancelChild}>
                                <button
                                  type="button"
                                  class="miao-press inline-flex items-center gap-1 rounded-lg border border-v2-border-border-muted px-2 py-1 text-[10.5px] miao-rust-text hover:bg-v2-background-bg-layer-01"
                                  onClick={() => void props.onCancelChild?.(card.sessionId)}
                                >
                                  <StopIcon class="size-2.5" />
                                  <span>{desktop.t("subagent.interrupt")}</span>
                                </button>
                              </Show>
                            </div>
                          </div>
                          <Show when={props.onFollowUpChild}>
                            <div class="mt-2 flex items-center gap-1.5">
                              <input
                                type="text"
                                class="min-w-0 flex-1 rounded-lg border border-v2-border-border-muted bg-v2-background-bg-base px-2 py-1 text-[11px] outline-none placeholder:text-v2-text-text-faint focus:border-v2-border-border-strong"
                                placeholder={desktop.t("subagent.followUpPlaceholder")}
                                value={subagentDrafts()[card.sessionId] ?? ""}
                                disabled={subagentBusyId() === card.sessionId}
                                onInput={(event) =>
                                  setSubagentDrafts((prev) => ({
                                    ...prev,
                                    [card.sessionId]: event.currentTarget.value,
                                  }))
                                }
                                onKeyDown={(event) => {
                                  if (event.key === "Enter") {
                                    event.preventDefault()
                                    void sendSubagentFollowUp(card)
                                  }
                                }}
                              />
                              <button
                                type="button"
                                disabled={
                                  subagentBusyId() === card.sessionId ||
                                  !(subagentDrafts()[card.sessionId] ?? "").trim()
                                }
                                class="miao-press inline-flex items-center gap-1 rounded-lg miao-accent-bg px-2 py-1 text-[10.5px] font-medium text-white hover:opacity-90 disabled:opacity-40"
                                onClick={() => void sendSubagentFollowUp(card)}
                              >
                                <SendIcon class="size-2.5" />
                                <span>{desktop.t("subagent.send")}</span>
                              </button>
                            </div>
                          </Show>
                        </div>
                      )}
                    </For>
                  </div>
                </div>
              </Show>
            </div>
              }
            >
              {(acpSession) => {
                const completedPlan = () =>
                  acpPlanEntries().filter((entry) => entry.status === "completed").length
                return (
                  <div class="miao-tab-enter flex flex-col gap-3">
                    {/* External ACP Live Plan */}
                    <Show when={acpPlanEntries().length > 0}>
                      <div class="rounded-2xl border border-v2-border-border-muted/75 bg-v2-background-bg-base p-3.5">
                        <div class="flex items-center justify-between gap-2">
                          <div class="flex items-center gap-1.5">
                            <ListChecksIcon class="size-3.5 shrink-0 miao-accent-text opacity-85" />
                            <span class="miao-kicker text-v2-text-text-faint">
                              {desktop.isZh() ? "外部代理执行计划" : "External Agent Plan"}
                            </span>
                          </div>
                          <span class="font-mono text-[11px] text-v2-text-text-faint">
                            {completedPlan()}/{acpPlanEntries().length}
                          </span>
                        </div>
                        <div class="mt-2 h-1.5 w-full overflow-hidden rounded-full bg-v2-background-bg-layer-02">
                          <div
                            class="miao-bar-grow miao-accent-bg h-full rounded-full"
                            style={{
                              width: `${Math.round((completedPlan() / Math.max(1, acpPlanEntries().length)) * 100)}%`,
                            }}
                          />
                        </div>
                        <div class="mt-2.5 flex flex-col gap-1.5">
                          <For each={acpPlanEntries()}>
                            {(entry) => (
                              <div class="flex items-start gap-2 rounded-xl border border-v2-border-border-muted/65 bg-v2-background-bg-deep/70 px-2.5 py-2">
                                <div class="mt-0.5">
                                  {todoIcon(
                                    entry.status === "completed"
                                      ? "completed"
                                      : entry.status === "in_progress"
                                        ? "in_progress"
                                        : entry.status === "cancelled"
                                          ? "cancelled"
                                          : "pending",
                                  )}
                                </div>
                                <div class="min-w-0 flex-1">
                                  <div
                                    class="text-12-regular leading-snug"
                                    classList={{
                                      "line-through text-v2-text-text-faint":
                                        entry.status === "completed" || entry.status === "cancelled",
                                      "text-v2-text-text-base":
                                        entry.status !== "completed" && entry.status !== "cancelled",
                                    }}
                                  >
                                    {entry.content}
                                  </div>
                                  <Show when={entry.priority}>
                                    <span class="mt-1 inline-block rounded bg-v2-background-bg-layer-01 px-1.5 py-0.5 text-[10px] text-v2-text-text-faint">
                                      {entry.priority}
                                    </span>
                                  </Show>
                                </div>
                              </div>
                            )}
                          </For>
                        </div>
                      </div>
                    </Show>

                    {/* External ACP Turn & Tool-Call Timeline */}
                    <div class="rounded-2xl border border-v2-border-border-muted/75 bg-v2-background-bg-base p-3.5">
                      <div class="flex items-center justify-between gap-2">
                        <div class="flex items-center gap-1.5">
                          <WrenchIcon class="size-3.5 shrink-0 miao-accent-text opacity-85" />
                          <span class="miao-kicker text-v2-text-text-faint">
                            {desktop.isZh() ? "外部代理执行步骤" : "External Agent Steps"}
                          </span>
                        </div>
                        <span class="font-mono text-[11px] text-v2-text-text-faint">
                          {acpSession().turns.length} {desktop.isZh() ? "轮" : "turns"}
                        </span>
                      </div>

                      <Show
                        when={acpSession().turns.length > 0}
                        fallback={
                          <p class="mt-2 text-11-regular text-v2-text-text-faint">
                            {desktop.isZh() ? "发送消息后将在此实时显示执行步骤与工具调用。" : "Steps and tool calls will appear here as turns run."}
                          </p>
                        }
                      >
                        <div class="mt-2.5 flex flex-col gap-2">
                          <For each={acpSession().turns}>
                            {(turn, idx) => (
                              <div class="rounded-xl border border-v2-border-border-muted/65 bg-v2-background-bg-deep/70 p-2.5">
                                <div class="flex items-start justify-between gap-2">
                                  <div class="min-w-0 flex-1">
                                    <div class="flex items-center gap-1.5">
                                      <span class="font-mono text-[10px] text-v2-text-text-faint">#{idx() + 1}</span>
                                      <span class="truncate text-11-medium text-v2-text-text-base">
                                        {turn.prompt || turn.attachments?.[0]?.name || (desktop.isZh() ? "（附件）" : "(Attachment)")}
                                      </span>
                                    </div>
                                    <div class="mt-1 flex flex-wrap items-center gap-1.5 font-mono text-[10px] text-v2-text-text-faint">
                                      <Show when={turn.model}>
                                        {(m) => <span class="rounded bg-v2-background-bg-layer-01 px-1.5 py-0.5">{m()}</span>}
                                      </Show>
                                      <Show when={turn.thoughtLevel}>
                                        {(lvl) => <span class="rounded bg-v2-background-bg-layer-01 px-1.5 py-0.5">{lvl()}</span>}
                                      </Show>
                                      <Show when={turn.usage && turn.usage.total_tokens > 0}>
                                        <span>{compactTokens(turn.usage!.total_tokens)} tok</span>
                                      </Show>
                                    </div>
                                  </div>
                                  <span
                                    class="shrink-0 rounded-full px-1.5 py-0.5 text-[10px]"
                                    classList={{
                                      "miao-accent-pill": turn.state === "running",
                                      "miao-rust-pill": turn.state === "error" || turn.state === "cancelled",
                                    }}
                                    style={
                                      turn.state === "done"
                                        ? { background: "rgba(16, 185, 129, 0.12)", color: "#059669" }
                                        : undefined
                                    }
                                  >
                                    {turn.state === "running"
                                      ? desktop.isZh()
                                        ? "运行中"
                                        : "Running"
                                      : turn.state === "done"
                                        ? desktop.isZh()
                                          ? "完成"
                                          : "Done"
                                        : turn.state === "cancelled"
                                          ? desktop.isZh()
                                            ? "已取消"
                                            : "Cancelled"
                                          : desktop.isZh()
                                            ? "出错"
                                            : "Error"}
                                  </span>
                                </div>

                                <Show when={turn.toolCalls.length > 0}>
                                  <div class="mt-2 flex flex-col gap-1 border-t border-v2-border-border-muted/50 pt-1.5">
                                    <For each={turn.toolCalls}>
                                      {(tc) => (
                                        <div class="flex items-center justify-between gap-2 text-[11px]">
                                          <span class="min-w-0 flex-1 truncate font-mono text-v2-text-text-muted">{tc.title}</span>
                                          <span class="shrink-0 rounded bg-v2-background-bg-layer-01 px-1.5 py-0.5 font-mono text-[9.5px] text-v2-text-text-faint">
                                            {tc.status}
                                          </span>
                                        </div>
                                      )}
                                    </For>
                                  </div>
                                </Show>

                                <Show when={turn.violations.length > 0}>
                                  <div class="mt-2 flex flex-col gap-1 rounded-lg border border-amber-500/35 bg-amber-500/10 px-2 py-1.5 text-[10.5px] text-v2-text-text-muted">
                                    <For each={turn.violations}>
                                      {(v) => (
                                        <div>
                                          <strong>{v.action}:</strong> {v.reason}
                                        </div>
                                      )}
                                    </For>
                                  </div>
                                </Show>
                              </div>
                            )}
                          </For>
                        </div>
                      </Show>
                    </div>
                  </div>
                )
              }}
            </Show>
          </Show>

          {/* Git Changes & Unified Diff */}
          <Show when={props.tab === "changes"}>
            <div class="miao-tab-enter flex flex-col gap-3">
              <div class="flex items-center justify-between gap-2">
                <div class="flex min-w-0 items-center gap-1.5 text-11-medium text-v2-text-text-muted">
                  <GitBranchIcon class="size-3.5 shrink-0" />
                  <span class="truncate">{props.vcsStatus?.branch ?? (props.vcsStatus?.repository ? "HEAD" : desktop.t("inspector.notGit"))}</span>
                  <Show when={(props.vcsStatus?.ahead ?? 0) > 0}>
                    <span class="rounded bg-v2-background-bg-layer-02 px-1 font-mono text-[11px]">↑{props.vcsStatus?.ahead}</span>
                  </Show>
                  <Show when={(props.vcsStatus?.behind ?? 0) > 0}>
                    <span class="rounded bg-v2-background-bg-layer-02 px-1 font-mono text-[11px]">↓{props.vcsStatus?.behind}</span>
                  </Show>
                </div>
                <div class="flex shrink-0 items-center gap-1">
                  <Show when={props.workspace}>
                    <button
                      type="button"
                      class="miao-press inline-flex h-6 items-center gap-1 rounded-md border border-v2-border-border-muted/75 px-1.5 text-[11px] text-v2-text-text-muted hover:bg-v2-background-bg-layer-01 hover:text-v2-text-text-base"
                      title={desktop.t("git.openMtty")}
                      onClick={() => void props.onRunShell(buildOpenInMttyCommand(props.workspace))}
                    >
                      <TerminalIcon class="size-3" />
                      <span>{desktop.t("git.openMtty")}</span>
                    </button>
                    <button
                      type="button"
                      class="miao-press inline-flex h-6 items-center gap-1 rounded-md border border-v2-border-border-muted/75 px-1.5 text-[11px] text-v2-text-text-muted hover:bg-v2-background-bg-layer-01 hover:text-v2-text-text-base"
                      title={desktop.t("git.openEditor")}
                      onClick={() => void props.onRunShell("code .")}
                    >
                      <ExternalLinkIcon class="size-3" />
                      <span>{desktop.t("git.openEditor")}</span>
                    </button>
                  </Show>
                  <button
                    type="button"
                    class="miao-press inline-flex size-6 items-center justify-center rounded-md text-v2-text-text-muted hover:bg-v2-background-bg-layer-01 hover:text-v2-text-text-base"
                    title="Refresh Git status"
                    onClick={props.onRefreshVcs}
                  >
                    <RefreshIcon class={`size-3.5 ${props.vcsLoading ? "animate-spin" : ""}`} />
                  </button>
                </div>
              </div>

              <Show
                when={props.vcsStatus?.repository}
                fallback={
                  <div class="flex flex-col items-center justify-center rounded-2xl border border-dashed border-v2-border-border-muted px-4 py-12 text-center">
                    <DiffIcon class="mb-2.5 size-5 text-v2-text-text-faint" />
                    <div class="text-12-medium text-v2-text-text-muted">{desktop.t("inspector.notGit")}</div>
                    <p class="mt-1 text-11-regular leading-relaxed text-v2-text-text-faint">
                      {desktop.t("inspector.notGitHint")}
                    </p>
                  </div>
                }
              >
                {/* T3-style One-Click Git Workflow Bar (Commit / Push / Create PR) */}
                <div class="flex flex-col gap-2 rounded-2xl border border-v2-border-border-muted/75 bg-v2-background-bg-base p-3">
                  <div class="flex items-center justify-between gap-2">
                    <div class="flex items-center gap-1.5">
                      <GitBranchIcon class="size-3.5 shrink-0 miao-accent-text" />
                      <span class="miao-kicker text-v2-text-text-faint">{desktop.t("git.actionsTitle")}</span>
                    </div>
                    <div class="flex items-center gap-1.5">
                      <Show when={props.onOpenDeliveryProof && props.hasActiveSession}>
                        <button
                          type="button"
                          class="miao-press inline-flex items-center gap-1 rounded-full border border-emerald-500/35 bg-emerald-500/10 px-2 py-0.5 text-[10.5px] font-medium text-emerald-700 hover:bg-emerald-500/15 dark:text-emerald-300"
                          title={desktop.t("proof.title")}
                          onClick={() => props.onOpenDeliveryProof?.()}
                        >
                          <CheckCircleIcon class="size-2.5 shrink-0" />
                          <span>{desktop.t("proof.button")}</span>
                        </button>
                      </Show>
                      <Show when={files().length > 0}>
                        <span class="miao-accent-pill rounded-full px-1.5 py-0.5 font-mono text-[11px]">
                          {files().length}
                        </span>
                      </Show>
                    </div>
                  </div>
                  <Show when={files().length > 0}>
                    <div class="flex items-center gap-1.5">
                      <input
                        type="text"
                        class="min-w-0 flex-1 rounded-xl border border-v2-border-border-muted bg-v2-background-bg-deep px-2.5 py-1.5 text-[11.5px] outline-none placeholder:text-v2-text-text-faint focus:border-v2-border-border-strong"
                        placeholder={desktop.t("git.commitPlaceholder")}
                        value={commitMessage()}
                        disabled={Boolean(gitBusy())}
                        onInput={(event) => setCommitMessage(event.currentTarget.value)}
                        onKeyDown={(event) => {
                          if (event.key === "Enter" && commitMessage().trim()) {
                            event.preventDefault()
                            void runGitAction("commit")
                          }
                        }}
                      />
                      <button
                        type="button"
                        disabled={Boolean(gitBusy()) || !commitMessage().trim()}
                        class="miao-press shrink-0 rounded-xl bg-v2-text-text-base px-2.5 py-1.5 text-[11.5px] font-medium text-v2-background-bg-base hover:opacity-90 disabled:opacity-35"
                        onClick={() => void runGitAction("commit")}
                      >
                        {gitBusy() === "commit" ? desktop.t("git.committing") : desktop.t("git.commit")}
                      </button>
                    </div>
                  </Show>
                  <div class="flex items-center gap-1.5">
                    <button
                      type="button"
                      disabled={Boolean(gitBusy())}
                      class="miao-press inline-flex h-7 flex-1 items-center justify-center gap-1 rounded-xl border border-v2-border-border-muted/80 bg-v2-background-bg-deep/70 px-2 text-[11.5px] font-medium text-v2-text-text-base hover:border-v2-border-border-strong hover:bg-v2-background-bg-layer-01 disabled:opacity-40"
                      onClick={() => void runGitAction("push")}
                    >
                      <ArrowUpRightIcon class="size-3 shrink-0" />
                      <span>{gitBusy() === "push" ? desktop.t("git.pushing") : desktop.t("git.push")}</span>
                    </button>
                    <button
                      type="button"
                      disabled={Boolean(gitBusy())}
                      class="miao-press inline-flex h-7 flex-1 items-center justify-center gap-1 rounded-xl border miao-accent-border miao-accent-pill px-2 text-[11.5px] font-medium hover:opacity-90 disabled:opacity-40"
                      onClick={() => openPrCreateForm()}
                    >
                      <GitBranchIcon class="size-3 shrink-0" />
                      <span>{gitBusy() === "pr" ? desktop.t("git.creatingPr") : desktop.t("git.createPr")}</span>
                    </button>
                    <button
                      type="button"
                      disabled={Boolean(gitBusy())}
                      class="miao-press inline-flex h-7 flex-1 items-center justify-center gap-1 whitespace-nowrap rounded-xl border border-v2-border-border-muted/80 bg-v2-background-bg-deep/70 px-2 text-[11.5px] font-medium text-v2-text-text-base hover:border-v2-border-border-strong hover:bg-v2-background-bg-layer-01 disabled:opacity-40"
                      onClick={() => void checkPrFeedback()}
                    >
                      <CheckCircleIcon class="size-3 shrink-0" />
                      <span>{gitBusy() === "prCheck" ? desktop.t("git.checkingPr") : desktop.t("git.checkPr")}</span>
                    </button>
                  </div>
                  <Show when={prCreateOpen()}>
                    <div class="flex flex-col gap-1.5 rounded-xl border border-v2-border-border-muted/80 bg-v2-background-bg-deep/60 p-2.5 text-[11px]">
                      <div class="flex items-center justify-between gap-2">
                        <span class="font-medium text-v2-text-text-base">{desktop.t("git.createPr")}</span>
                        <Show when={repoAccounts()}>
                          {(acc) => (
                            <span class="truncate rounded-md bg-v2-background-bg-base/80 px-1.5 py-0.5 font-mono text-[10px] text-v2-text-text-muted">
                              {formatRepoAccountBadge(acc(), desktop.isZh())}
                            </span>
                          )}
                        </Show>
                      </div>
                      <input
                        type="text"
                        class="w-full rounded-lg border border-v2-border-border-muted bg-v2-background-bg-base px-2 py-1 text-[11px] outline-none placeholder:text-v2-text-text-faint focus:border-v2-border-border-strong"
                        placeholder={desktop.t("git.prTitlePlaceholder")}
                        value={prDraftTitle()}
                        disabled={Boolean(gitBusy())}
                        onInput={(event) => setPrDraftTitle(event.currentTarget.value)}
                      />
                      <div class="flex items-center gap-1.5">
                        <input
                          type="text"
                          class="min-w-0 flex-1 rounded-lg border border-v2-border-border-muted bg-v2-background-bg-base px-2 py-1 font-mono text-[10.5px] outline-none placeholder:text-v2-text-text-faint focus:border-v2-border-border-strong"
                          placeholder={desktop.t("git.prHeadPlaceholder")}
                          value={prDraftHead()}
                          disabled={Boolean(gitBusy())}
                          onInput={(event) => setPrDraftHead(event.currentTarget.value)}
                        />
                        <span class="text-v2-text-text-faint">→</span>
                        <input
                          type="text"
                          class="w-24 rounded-lg border border-v2-border-border-muted bg-v2-background-bg-base px-2 py-1 font-mono text-[10.5px] outline-none placeholder:text-v2-text-text-faint focus:border-v2-border-border-strong"
                          placeholder={desktop.t("git.prBasePlaceholder")}
                          value={prDraftBase()}
                          disabled={Boolean(gitBusy())}
                          onInput={(event) => setPrDraftBase(event.currentTarget.value)}
                        />
                      </div>
                      <textarea
                        rows={3}
                        class="w-full resize-none rounded-lg border border-v2-border-border-muted bg-v2-background-bg-base px-2 py-1 text-[10.5px] outline-none placeholder:text-v2-text-text-faint focus:border-v2-border-border-strong"
                        placeholder={desktop.t("git.prBodyPlaceholder")}
                        value={prDraftBody()}
                        disabled={Boolean(gitBusy())}
                        onInput={(event) => setPrDraftBody(event.currentTarget.value)}
                      />
                      <div class="flex items-center justify-end gap-1.5">
                        <button
                          type="button"
                          class="miao-press rounded-lg px-2 py-1 text-[10.5px] text-v2-text-text-muted hover:text-v2-text-text-base"
                          onClick={() => setPrCreateOpen(false)}
                        >
                          {desktop.t("git.prCancelCreate")}
                        </button>
                        <button
                          type="button"
                          disabled={Boolean(gitBusy()) || !prDraftTitle().trim() || !prDraftHead().trim()}
                          class="miao-press rounded-lg miao-accent-bg px-2.5 py-1 text-[10.5px] font-medium text-white hover:opacity-90 disabled:opacity-40"
                          onClick={() => void submitCreatePr()}
                        >
                          {gitBusy() === "pr" ? desktop.t("git.creatingPr") : desktop.t("git.prSubmitCreate")}
                        </button>
                      </div>
                    </div>
                  </Show>
                  <Show when={openPrs().length > 0}>
                    <div class="flex flex-wrap items-center gap-1 pt-0.5">
                      <For each={openPrs().slice(0, 4)}>
                        {(pr) => (
                          <button
                            type="button"
                            disabled={Boolean(gitBusy())}
                            class="miao-press inline-flex max-w-[140px] items-center gap-1 truncate rounded-lg border border-v2-border-border-muted/70 bg-v2-background-bg-deep/60 px-2 py-0.5 text-[10.5px] text-v2-text-text-muted hover:border-v2-border-border-strong hover:text-v2-text-text-base disabled:opacity-40"
                            title={`#${pr.number} ${pr.title}`}
                            onClick={() => void checkPrFeedback(pr.number)}
                          >
                            <span class="font-mono text-[10px] miao-accent-text">#{pr.number}</span>
                            <span class="truncate">{pr.title}</span>
                          </button>
                        )}
                      </For>
                    </div>
                  </Show>
                  <Show when={prFeedback()}>
                    {(_) => {
                      const fb = () => prFeedback()!
                      const hasIssues = () => fb().failedChecks.length > 0 || fb().reviewNotes.length > 0
                      const isClosed = () => (fb().state ?? "open").toLowerCase() !== "open"
                      return (
                        <div
                          class="flex flex-col gap-2 rounded-xl border p-2.5 text-[11px]"
                          classList={{
                            "miao-rust-surface": hasIssues(),
                            "border-v2-border-border-muted/80 bg-v2-background-bg-deep/60": !hasIssues(),
                          }}
                        >
                          <div class="flex items-start justify-between gap-2">
                            <div class="min-w-0 flex-1">
                              <div class="flex flex-wrap items-center gap-1.5">
                                <span class="font-medium text-v2-text-text-base">PR #{fb().number}</span>
                                <Show when={fb().draft}>
                                  <span class="rounded bg-v2-background-bg-base/80 px-1.5 py-0.5 text-[9.5px] text-v2-text-text-muted">
                                    {desktop.t("git.prDraft")}
                                  </span>
                                </Show>
                                <Show when={isClosed()}>
                                  <span class="rounded bg-v2-background-bg-base/80 px-1.5 py-0.5 text-[9.5px] text-v2-text-text-muted">
                                    {desktop.t("git.prStateClosed")}
                                  </span>
                                </Show>
                                <Show when={repoAccounts()}>
                                  {(acc) => (
                                    <span class="truncate rounded bg-v2-background-bg-base/80 px-1.5 py-0.5 font-mono text-[9.5px] text-v2-text-text-faint">
                                      {formatRepoAccountBadge(acc(), desktop.isZh())}
                                    </span>
                                  )}
                                </Show>
                              </div>
                              <div class="mt-0.5 truncate text-[10.5px] text-v2-text-text-muted" title={fb().title}>
                                {fb().title}
                              </div>
                              <div class="mt-1 flex flex-wrap items-center gap-1.5 text-[10px] text-v2-text-text-faint">
                                <Show when={(fb().passedChecks ?? 0) > 0}>
                                  <span class="text-emerald-600 dark:text-emerald-400">
                                    {desktop.t("git.prPassedCount", { count: fb().passedChecks ?? 0 })}
                                  </span>
                                </Show>
                                <Show when={fb().pendingChecks > 0}>
                                  <span>{desktop.t("git.prPending", { count: fb().pendingChecks })}</span>
                                </Show>
                                <Show when={fb().failedChecks.length > 0}>
                                  <span class="font-medium text-rose-600 dark:text-rose-400">
                                    {desktop.t("git.prFailedCount", { count: fb().failedChecks.length })}
                                  </span>
                                </Show>
                                <Show when={fb().reviewNotes.length > 0}>
                                  <span>{desktop.t("git.prReviewCount", { count: fb().reviewNotes.length })}</span>
                                </Show>
                              </div>
                            </div>
                            <button
                              type="button"
                              class="shrink-0 text-v2-text-text-faint hover:text-v2-text-text-base"
                              onClick={() => {
                                setPrFeedback(undefined)
                                setConfirmPrAction(undefined)
                              }}
                            >
                              ×
                            </button>
                          </div>
                          <Show when={fb().failedChecks.length > 0}>
                            <div class="flex flex-wrap gap-1">
                              <For each={fb().failedChecks.slice(0, 4)}>
                                {(check) => (
                                  <span class="truncate rounded-md bg-v2-background-bg-base/80 px-1.5 py-0.5 font-mono text-[10px]">
                                    {check.name}
                                  </span>
                                )}
                              </For>
                            </div>
                          </Show>
                          <div class="flex flex-wrap items-center justify-end gap-1.5">
                            <Show when={fb().url}>
                              {(url) => (
                                <button
                                  type="button"
                                  class="miao-press rounded-lg px-2 py-1 text-[10.5px] font-medium text-v2-text-text-muted hover:bg-v2-background-bg-base/60 hover:text-v2-text-text-base"
                                  onClick={() => props.onOpenPath(url())}
                                >
                                  {desktop.t("git.openPr")}
                                </button>
                              )}
                            </Show>
                            <Show when={props.onSendPrompt}>
                              <button
                                type="button"
                                class="miao-press rounded-lg border border-v2-border-border-muted/80 bg-v2-background-bg-base/80 px-2 py-1 text-[10.5px] font-medium text-v2-text-text-base hover:border-v2-border-border-strong"
                                onClick={() => void sendPrReviewGuideToAi()}
                              >
                                {desktop.t("git.prReviewGuide")}
                              </button>
                            </Show>
                            <Show when={props.onSendPrompt && hasIssues()}>
                              <button
                                type="button"
                                class="miao-press inline-flex items-center gap-1 rounded-lg miao-accent-bg px-2.5 py-1 text-[10.5px] font-medium text-white hover:opacity-90"
                                onClick={() => void sendPrFeedbackToAi()}
                              >
                                <SendIcon class="size-2.5" />
                                <span>{desktop.t("git.fixPrWithAi")}</span>
                              </button>
                            </Show>
                          </div>
                          <Show when={props.onCommentPr}>
                            <div class="flex items-center gap-1.5 border-t border-v2-border-border-muted/60 pt-2">
                              <input
                                type="text"
                                class="min-w-0 flex-1 rounded-lg border border-v2-border-border-muted bg-v2-background-bg-base px-2 py-1 text-[10.5px] outline-none placeholder:text-v2-text-text-faint focus:border-v2-border-border-strong"
                                placeholder={desktop.t("git.prCommentPlaceholder")}
                                value={prCommentText()}
                                disabled={Boolean(gitBusy())}
                                onInput={(event) => setPrCommentText(event.currentTarget.value)}
                                onKeyDown={(event) => {
                                  if (event.key === "Enter" && prCommentText().trim()) {
                                    event.preventDefault()
                                    void submitPrComment()
                                  }
                                }}
                              />
                              <button
                                type="button"
                                disabled={Boolean(gitBusy()) || !prCommentText().trim()}
                                class="miao-press shrink-0 rounded-lg border border-v2-border-border-muted bg-v2-background-bg-base px-2 py-1 text-[10.5px] font-medium text-v2-text-text-base hover:border-v2-border-border-strong disabled:opacity-40"
                                onClick={() => void submitPrComment()}
                              >
                                {gitBusy() === "prComment" ? desktop.t("git.prPostingComment") : desktop.t("git.prPostComment")}
                              </button>
                            </div>
                          </Show>
                          <Show when={!isClosed() && (props.onMergePr || props.onClosePr)}>
                            <div class="flex flex-wrap items-center justify-between gap-1.5 border-t border-v2-border-border-muted/60 pt-2">
                              <Show when={props.onMergePr}>
                                <div class="flex items-center gap-1">
                                  <select
                                    class="rounded-lg border border-v2-border-border-muted bg-v2-background-bg-base px-1.5 py-1 text-[10px] text-v2-text-text-base outline-none"
                                    value={prMergeMethod()}
                                    disabled={Boolean(gitBusy())}
                                    onChange={(event) =>
                                      setPrMergeMethod(event.currentTarget.value as "squash" | "merge" | "rebase")
                                    }
                                  >
                                    <option value="squash">squash</option>
                                    <option value="merge">merge</option>
                                    <option value="rebase">rebase</option>
                                  </select>
                                  <Show
                                    when={confirmPrAction() === "merge"}
                                    fallback={
                                      <button
                                        type="button"
                                        disabled={Boolean(gitBusy())}
                                        class="miao-press rounded-lg border border-emerald-500/40 bg-emerald-500/10 px-2 py-1 text-[10.5px] font-medium text-emerald-700 hover:bg-emerald-500/20 disabled:opacity-40 dark:text-emerald-300"
                                        onClick={() => setConfirmPrAction("merge")}
                                      >
                                        {desktop.t("git.prMerge")}
                                      </button>
                                    }
                                  >
                                    <button
                                      type="button"
                                      disabled={Boolean(gitBusy())}
                                      class="miao-press rounded-lg bg-emerald-600 px-2 py-1 text-[10.5px] font-medium text-white hover:opacity-90 disabled:opacity-40"
                                      onClick={() => void submitPrMerge()}
                                    >
                                      {gitBusy() === "prMerge"
                                        ? desktop.t("git.prMerging")
                                        : desktop.t("git.prConfirmMerge", { method: prMergeMethod() })}
                                    </button>
                                  </Show>
                                </div>
                              </Show>
                              <Show when={props.onClosePr}>
                                <Show
                                  when={confirmPrAction() === "close"}
                                  fallback={
                                    <button
                                      type="button"
                                      disabled={Boolean(gitBusy())}
                                      class="miao-press rounded-lg px-2 py-1 text-[10.5px] text-v2-text-text-muted hover:text-rose-600 disabled:opacity-40 dark:hover:text-rose-400"
                                      onClick={() => setConfirmPrAction("close")}
                                    >
                                      {desktop.t("git.prClose")}
                                    </button>
                                  }
                                >
                                  <button
                                    type="button"
                                    disabled={Boolean(gitBusy())}
                                    class="miao-press rounded-lg bg-rose-600 px-2 py-1 text-[10.5px] font-medium text-white hover:opacity-90 disabled:opacity-40"
                                    onClick={() => void submitPrClose()}
                                  >
                                    {gitBusy() === "prClose" ? desktop.t("git.prClosing") : desktop.t("git.prConfirmClose")}
                                  </button>
                                </Show>
                              </Show>
                            </div>
                          </Show>
                        </div>
                      )
                    }}
                  </Show>
                  <Show when={gitNotice()}>
                    {(notice) => (
                      <div
                        class="flex items-center justify-between gap-2 rounded-xl border px-2.5 py-1.5 text-[11px]"
                        classList={{
                          "miao-accent-surface text-v2-text-text-base": notice().ok,
                          "miao-rust-surface": !notice().ok,
                        }}
                      >
                        <span class="min-w-0 truncate font-mono" title={notice().text}>
                          {notice().text}
                        </span>
                        <Show when={notice().url}>
                          {(url) => (
                            <button
                              type="button"
                              class="miao-press shrink-0 font-medium miao-accent-text hover:underline"
                              onClick={() => props.onOpenPath(url())}
                            >
                              {desktop.t("git.openPr")}
                            </button>
                          )}
                        </Show>
                      </div>
                    )}
                  </Show>
                </div>

                {/* Self-Healing Verify Loop Card (Test / Lint -> Auto-Fix with AI) */}
                <div class="flex flex-col gap-2 rounded-2xl border border-v2-border-border-muted/75 bg-v2-background-bg-base p-3">
                  <div class="flex items-center justify-between gap-2">
                    <div class="flex items-center gap-1.5">
                      <CheckCircleIcon class="size-3.5 shrink-0 miao-accent-text" />
                      <span class="miao-kicker text-v2-text-text-faint">{desktop.t("verify.title")}</span>
                    </div>
                    <Show when={verifyResult()}>
                      {(res) => (
                        <span
                          class="rounded-full px-1.5 py-0.5 text-[10px] font-medium"
                          classList={{
                            "bg-emerald-500/15 text-emerald-600 dark:text-emerald-400": res().ok,
                            "miao-rust-pill": !res().ok,
                          }}
                        >
                          {res().ok
                            ? desktop.t("verify.passed")
                            : desktop.t("verify.failed", { code: res().exitCode ?? 1 })}
                        </span>
                      )}
                    </Show>
                  </div>
                  <div class="flex flex-wrap items-center gap-1">
                    <For each={VERIFY_PRESETS}>
                      {(preset) => (
                        <button
                          type="button"
                          disabled={verifyRunning()}
                          class="miao-press rounded-md border border-v2-border-border-muted/75 bg-v2-background-bg-deep/70 px-1.5 py-0.5 font-mono text-[10px] text-v2-text-text-muted hover:border-v2-border-border-strong hover:text-v2-text-text-base disabled:opacity-40"
                          onClick={() => setAndSaveVerifyCmd(preset.command)}
                        >
                          {preset.label}
                        </button>
                      )}
                    </For>
                  </div>
                  <div class="flex items-center gap-1.5">
                    <input
                      type="text"
                      class="min-w-0 flex-1 rounded-xl border border-v2-border-border-muted bg-v2-background-bg-deep px-2.5 py-1.5 font-mono text-[11px] outline-none placeholder:text-v2-text-text-faint focus:border-v2-border-border-strong"
                      placeholder={desktop.t("verify.placeholder")}
                      value={verifyCmd()}
                      disabled={verifyRunning()}
                      onInput={(event) => setAndSaveVerifyCmd(event.currentTarget.value)}
                      onKeyDown={(event) => {
                        if (event.key === "Enter" && verifyCmd().trim()) {
                          event.preventDefault()
                          void runVerifyCommand()
                        }
                      }}
                    />
                    <button
                      type="button"
                      disabled={verifyRunning() || !verifyCmd().trim()}
                      class="miao-press shrink-0 rounded-xl bg-v2-text-text-base px-2.5 py-1.5 text-[11px] font-medium text-v2-background-bg-base hover:opacity-90 disabled:opacity-40"
                      onClick={() => void runVerifyCommand()}
                    >
                      {verifyRunning() ? desktop.t("verify.running") : desktop.t("verify.run")}
                    </button>
                  </div>
                  <Show when={verifyResult()}>
                    {(res) => (
                      <div class="flex flex-col gap-1.5">
                        <Show when={res().output.trim()}>
                          <pre class="max-h-32 overflow-auto rounded-xl border border-v2-border-border-muted/70 bg-v2-background-bg-deep p-2 font-mono text-[10.5px] leading-relaxed text-v2-text-text-muted whitespace-pre-wrap break-words">
                            {trimVerifyOutput(res().output, 1400)}
                          </pre>
                        </Show>
                        <Show when={!res().ok && props.onSendPrompt}>
                          <button
                            type="button"
                            class="miao-press inline-flex items-center justify-center gap-1.5 rounded-xl miao-accent-bg px-3 py-1.5 text-[11.5px] font-medium text-white hover:opacity-90"
                            onClick={() => void sendVerifyFailureToAi()}
                          >
                            <SendIcon class="size-3" />
                            <span>{desktop.t("verify.fixWithAi")}</span>
                          </button>
                        </Show>
                      </div>
                    )}
                  </Show>
                </div>

                <Show
                  when={files().length > 0}
                  fallback={
                    <div class="flex flex-col items-center justify-center rounded-2xl border border-dashed border-v2-border-border-muted px-4 py-10 text-center">
                      <CheckCircleIcon class="mb-2 size-5 miao-accent-text" />
                      <div class="text-12-medium text-v2-text-text-muted">{desktop.t("inspector.cleanTree")}</div>
                    </div>
                  }
                >
                  {/* Queued Inline Diff Review Comments Bar */}
                  <Show when={reviewComments().length > 0}>
                    <div class="miao-accent-surface flex items-center justify-between gap-2 rounded-2xl border px-3 py-2 text-[11.5px]">
                      <span class="min-w-0 truncate font-medium text-v2-text-text-base">
                        {desktop.t("diff.reviewQueue", { count: reviewComments().length })}
                      </span>
                      <div class="flex shrink-0 items-center gap-1.5">
                        <button
                          type="button"
                          class="miao-press rounded-lg px-2 py-0.5 text-[11px] text-v2-text-text-muted hover:bg-v2-background-bg-layer-01 hover:text-v2-text-text-base"
                          onClick={() => setReviewComments([])}
                        >
                          {desktop.t("diff.clearReview")}
                        </button>
                        <button
                          type="button"
                          class="miao-press rounded-lg miao-accent-bg px-2.5 py-0.5 text-[11px] font-medium text-white hover:opacity-90"
                          onClick={() => void sendQueuedReview()}
                        >
                          {desktop.t("diff.sendReview")}
                        </button>
                      </div>
                    </div>
                  </Show>

                  {/* Diff Scope Toggle (All Working Tree vs Latest Turn) */}
                  <Show when={(props.latestTurnPaths?.size ?? 0) > 0}>
                    <div class="inline-flex items-center self-start rounded-xl border border-v2-border-border-muted/75 bg-v2-background-bg-base p-0.5 text-[11px]">
                      <button
                        type="button"
                        class="miao-press rounded-lg px-2.5 py-1 font-medium"
                        classList={{
                          "bg-v2-background-bg-layer-02 text-v2-text-text-base": diffScope() === "all",
                          "text-v2-text-text-faint hover:text-v2-text-text-base": diffScope() !== "all",
                        }}
                        onClick={() => setDiffScope("all")}
                      >
                        {desktop.t("diff.scopeAll")} ({files().length})
                      </button>
                      <button
                        type="button"
                        class="miao-press rounded-lg px-2.5 py-1 font-medium"
                        classList={{
                          "miao-accent-pill": diffScope() === "latest",
                          "text-v2-text-text-faint hover:text-v2-text-text-base": diffScope() !== "latest",
                        }}
                        onClick={() => setDiffScope("latest")}
                      >
                        {desktop.t("diff.scopeLatest")} ({latestScopedFiles().length})
                      </button>
                    </div>
                  </Show>

                  <div class="flex max-h-52 flex-col gap-1 overflow-y-auto rounded-2xl border border-v2-border-border-muted/75 bg-v2-background-bg-base p-1.5">
                    <For each={visibleFiles()}>
                      {(file) => {
                        const badge = statusBadge(file)
                        const active = () => props.selectedDiffPath === file.path
                        const commentCount = () => reviewComments().filter((c) => c.path === file.path).length
                        return (
                          <button
                            type="button"
                            class="miao-press flex w-full items-center gap-2 rounded-xl px-2.5 py-1.5 text-left"
                            classList={{
                              "bg-v2-background-bg-layer-02 text-v2-text-text-base": active(),
                              "text-v2-text-text-muted hover:bg-v2-background-bg-layer-01 hover:text-v2-text-text-base": !active(),
                            }}
                            onClick={() => {
                              setConfirmDiscardPath(undefined)
                              props.onSelectDiffPath(file.path)
                            }}
                          >
                            <span class={`inline-flex size-4 shrink-0 items-center justify-center rounded font-mono text-[11px] font-semibold ${badge.tone}`}>
                              {badge.label}
                            </span>
                            <span class="min-w-0 flex-1 truncate font-mono text-[11px]">{file.path}</span>
                            <Show when={commentCount() > 0}>
                              <span class="miao-accent-pill shrink-0 rounded-full px-1.5 font-mono text-[10px] font-semibold">
                                {commentCount()}
                              </span>
                            </Show>
                          </button>
                        )
                      }}
                    </For>
                  </div>

                  <Show
                    when={props.selectedDiffPath}
                    fallback={
                      <p class="py-4 text-center text-11-regular text-v2-text-text-faint">{desktop.t("inspector.selectFile")}</p>
                    }
                  >
                    {(path) => {
                      const isUntracked = () =>
                        Boolean(props.selectedDiff?.untracked) ||
                        files().some((f) => f.path === path() && f.kind === "untracked")
                      return (
                        <div class="flex flex-col gap-2">
                          <div class="flex flex-wrap items-center justify-between gap-1.5">
                            <span class="min-w-0 flex-1 truncate font-mono text-[11px] text-v2-text-text-base" title={path()}>
                              {path()}
                            </span>
                            <div class="flex shrink-0 items-center gap-1">
                              <Show when={props.selectedDiff?.diff}>
                                {(diffText) => (
                                  <button
                                    type="button"
                                    class="miao-press rounded-lg border border-v2-border-border-muted px-2 py-0.5 text-[11px] text-v2-text-text-muted hover:bg-v2-background-bg-layer-01"
                                    onClick={() => {
                                      void navigator.clipboard.writeText(diffText()).then(() => {
                                        setCopiedDiff(true)
                                        setTimeout(() => setCopiedDiff(false), 1400)
                                      })
                                    }}
                                  >
                                    {copiedDiff() ? "OK" : desktop.t("inspector.copyDiff")}
                                  </button>
                                )}
                              </Show>
                              <button
                                type="button"
                                class="miao-press inline-flex items-center gap-1 rounded-lg border border-v2-border-border-muted px-2 py-0.5 text-[11px] text-v2-text-text-muted hover:bg-v2-background-bg-layer-01"
                                title={desktop.t("git.editInMtty")}
                                onClick={() => {
                                  const cmd = buildEditInMttyCommand(resolveFilePath(props.workspace, path()))
                                  if (cmd) void props.onRunShell(cmd)
                                }}
                              >
                                <TerminalIcon class="size-3" />
                                <span>mtty</span>
                              </button>
                              <button
                                type="button"
                                class="miao-press inline-flex items-center gap-1 rounded-lg border border-v2-border-border-muted px-2 py-0.5 text-[11px] text-v2-text-text-muted hover:bg-v2-background-bg-layer-01"
                                onClick={() => props.onOpenPath(resolveFilePath(props.workspace, path()))}
                              >
                                <ExternalLinkIcon class="size-3" />
                                {desktop.t("inspector.openFile")}
                              </button>
                              <button
                                type="button"
                                disabled={Boolean(gitBusy())}
                                class="miao-press rounded-lg border px-2 py-0.5 text-[11px] transition-colors disabled:opacity-40"
                                classList={{
                                  "miao-rust-surface font-medium": confirmDiscardPath() === path(),
                                  "border-v2-border-border-muted text-v2-text-text-faint hover:text-v2-text-text-base": confirmDiscardPath() !== path(),
                                }}
                                onClick={() => {
                                  if (confirmDiscardPath() === path()) {
                                    void discardSelectedFile(path(), isUntracked())
                                    return
                                  }
                                  setConfirmDiscardPath(path())
                                }}
                              >
                                {confirmDiscardPath() === path() ? desktop.t("diff.discardConfirm") : desktop.t("diff.discard")}
                              </button>
                            </div>
                          </div>
                          <Show when={props.diffLoading}>
                            <div class="py-4 text-center text-11-regular text-v2-text-text-faint">Loading diff…</div>
                          </Show>
                          <Show when={!props.diffLoading && props.selectedDiff?.untracked}>
                            <div class="rounded-xl border border-v2-border-border-muted bg-v2-background-bg-base p-3 text-11-regular text-v2-text-text-muted">
                              {desktop.t("inspector.untracked")}
                            </div>
                          </Show>
                          <Show when={!props.diffLoading && props.selectedDiff?.diff}>
                            {(diff) => (
                              <UnifiedDiffView
                                path={path()}
                                diff={diff()}
                                comments={reviewComments()}
                                onAddComment={addReviewComment}
                                onSendImmediateComment={props.onSendPrompt ? (item) => void sendImmediateReviewComment(item) : undefined}
                                onRemoveComment={removeReviewComment}
                              />
                            )}
                          </Show>
                          <Show when={props.selectedDiff?.truncated}>
                            <div class="text-[11px] miao-accent-text">{desktop.t("inspector.truncated")}</div>
                          </Show>
                        </div>
                      )
                    }}
                  </Show>
                </Show>
              </Show>
            </div>
          </Show>

          {/* Terminal, Artifacts & Background Jobs */}
          <Show when={props.tab === "activity"}>
            <div class="miao-tab-enter flex flex-col gap-3.5">
              {/* Quick Workspace Shell */}
              <div class="flex flex-col gap-2 rounded-2xl border border-v2-border-border-muted/75 bg-v2-background-bg-base p-3.5">
                <div class="flex items-center gap-1.5">
                  <TerminalIcon class="size-3.5 text-v2-text-text-muted" />
                  <span class="miao-kicker text-v2-text-text-faint">{desktop.t("inspector.shellTitle")}</span>
                </div>
                <div class="flex items-center gap-1.5">
                  <input
                    type="text"
                    class="min-w-0 flex-1 rounded-xl border border-v2-border-border-muted bg-v2-background-bg-deep px-2.5 py-1.5 font-mono text-[11px] outline-none placeholder:text-v2-text-text-faint focus:border-v2-border-border-strong"
                    placeholder={desktop.t("inspector.shellPlaceholder")}
                    value={shellInput()}
                    disabled={shellRunning()}
                    onInput={(event) => setShellInput(event.currentTarget.value)}
                    onKeyDown={(event) => {
                      if (event.key === "Enter") {
                        event.preventDefault()
                        void runShellCommand()
                      }
                    }}
                  />
                  <button
                    type="button"
                    disabled={shellRunning() || !shellInput().trim()}
                    class="miao-press rounded-xl bg-v2-text-text-base px-3 py-1.5 text-11-medium text-v2-background-bg-base hover:opacity-90 disabled:opacity-40"
                    onClick={() => void runShellCommand()}
                  >
                    {shellRunning() ? desktop.t("inspector.shellRunning") : desktop.t("inspector.shellRun")}
                  </button>
                </div>
                <div class="flex flex-wrap items-center gap-1.5">
                  <span class="text-[11px] text-v2-text-text-faint">{desktop.t("inspector.quickScripts")}</span>
                  <For each={QUICK_SCRIPTS}>
                    {(cmd) => (
                      <button
                        type="button"
                        disabled={shellRunning()}
                        class="miao-press rounded-lg border border-v2-border-border-muted/80 bg-v2-background-bg-deep/75 px-2 py-0.5 font-mono text-[11px] text-v2-text-text-muted hover:border-v2-border-border-strong hover:text-v2-text-text-base disabled:opacity-40"
                        onClick={() => void runShellCommand(cmd)}
                      >
                        {cmd}
                      </button>
                    )}
                  </For>
                </div>
                <Show when={shellLog().length > 0}>
                  <div class="flex max-h-56 flex-col gap-2 overflow-y-auto pt-1">
                    <For each={shellLog()}>
                      {(entry) => (
                        <div class="rounded-xl border border-v2-border-border-muted/80 bg-v2-background-bg-deep p-2.5">
                          <div class="flex items-center justify-between gap-2 font-mono text-[11px]">
                            <span class="truncate text-v2-text-text-base">$ {entry.cmd}</span>
                            <Show when={entry.exitCode !== undefined}>
                              <span class={entry.exitCode === 0 ? "miao-accent-text" : "miao-rust-text font-semibold"}>
                                exit {entry.exitCode}
                              </span>
                            </Show>
                          </div>
                          <pre class="mt-1.5 max-h-36 overflow-auto whitespace-pre-wrap break-words font-mono text-[11.5px] leading-relaxed text-v2-text-text-muted">
                            {entry.out}
                          </pre>
                        </div>
                      )}
                    </For>
                  </div>
                </Show>
              </div>

              {/* Creator Mode · Sandboxed Workspace Widgets */}
              <div class="rounded-2xl border border-v2-border-border-muted/75 bg-v2-background-bg-base p-3.5">
                <div class="flex items-center justify-between gap-2">
                  <div class="flex items-center gap-1.5">
                    <SparklesIcon class="size-3.5 shrink-0 miao-accent-text opacity-85" />
                    <span class="miao-kicker text-v2-text-text-faint">{desktop.t("creator.title")}</span>
                  </div>
                  <Show when={props.workspace && props.onLoadWorkspaceWidgets}>
                    <button
                      type="button"
                      disabled={creatorScanning()}
                      class="miao-press inline-flex items-center gap-1 rounded-lg border border-v2-border-border-muted px-2 py-0.5 text-[10.5px] text-v2-text-text-muted hover:bg-v2-background-bg-layer-01 hover:text-v2-text-text-base disabled:opacity-45"
                      onClick={() => void scanWorkspaceWidgets()}
                    >
                      <RefreshIcon class="size-2.5" />
                      <span>{desktop.t("creator.scan")}</span>
                    </button>
                  </Show>
                </div>

                <Show when={props.onSendPrompt}>
                  <div class="mt-2 flex items-center gap-1.5">
                    <input
                      type="text"
                      class="min-w-0 flex-1 rounded-xl border border-v2-border-border-muted bg-v2-background-bg-deep px-2.5 py-1.5 text-[11px] outline-none placeholder:text-v2-text-text-faint focus:border-v2-border-border-strong"
                      placeholder={desktop.t("creator.placeholder")}
                      value={creatorDraft()}
                      onInput={(event) => setCreatorDraft(event.currentTarget.value)}
                      onKeyDown={(event) => {
                        if (event.key === "Enter" && creatorDraft().trim()) {
                          event.preventDefault()
                          const req = creatorDraft().trim()
                          setCreatorDraft("")
                          void props.onSendPrompt?.(buildCreatorModePrompt(req, desktop.isZh()))
                        }
                      }}
                    />
                    <button
                      type="button"
                      disabled={!creatorDraft().trim()}
                      class="miao-press rounded-xl miao-accent-bg px-2.5 py-1.5 text-[11px] font-medium text-white hover:opacity-90 disabled:opacity-40"
                      onClick={() => {
                        const req = creatorDraft().trim()
                        if (!req) return
                        setCreatorDraft("")
                        void props.onSendPrompt?.(buildCreatorModePrompt(req, desktop.isZh()))
                      }}
                    >
                      {desktop.t("creator.generate")}
                    </button>
                  </div>
                </Show>

                <div class="mt-2 flex flex-wrap items-center gap-1.5">
                  <span class="text-[10.5px] text-v2-text-text-faint">{desktop.t("creator.starters")}</span>
                  <For each={builtinStarterWidgets(desktop.isZh())}>
                    {(starter) => (
                      <button
                        type="button"
                        class="miao-press rounded-lg border border-v2-border-border-muted/80 bg-v2-background-bg-deep/75 px-2 py-0.5 text-[10.5px] text-v2-text-text-muted hover:border-v2-border-border-strong hover:text-v2-text-text-base"
                        onClick={() => mountWidget(starter)}
                      >
                        + {starter.title}
                      </button>
                    )}
                  </For>
                </div>

                <Show
                  when={creatorWidgets().length > 0}
                  fallback={
                    <p class="mt-2 text-11-regular leading-relaxed text-v2-text-text-faint">
                      {desktop.t("creator.emptyHint")}
                    </p>
                  }
                >
                  <div class="mt-2.5 flex flex-col gap-2.5">
                    <For each={creatorWidgets()}>
                      {(widget) => (
                        <div class="overflow-hidden rounded-xl border border-v2-border-border-muted/75 bg-v2-background-bg-deep/70">
                          <div class="flex items-center justify-between gap-2 border-b border-v2-border-border-muted/60 px-2.5 py-1.5">
                            <div class="min-w-0">
                              <div class="truncate text-11-medium text-v2-text-text-base">{widget.title}</div>
                              <Show when={widget.description}>
                                <div class="truncate text-[10px] text-v2-text-text-faint">{widget.description}</div>
                              </Show>
                            </div>
                            <button
                              type="button"
                              class="miao-press shrink-0 rounded-md border border-v2-border-border-muted px-1.5 py-0.5 text-[10px] text-v2-text-text-faint hover:text-v2-text-text-base"
                              onClick={() => unmountWidget(widget.id)}
                            >
                              {desktop.t("creator.remove")}
                            </button>
                          </div>
                          <iframe
                            sandbox="allow-scripts"
                            title={widget.title}
                            srcdoc={buildSandboxedWidgetSrcDoc(widget, isDarkSurface())}
                            style={{ height: `${widget.height}px` }}
                            class="block w-full border-0 bg-transparent"
                          />
                        </div>
                      )}
                    </For>
                  </div>
                </Show>
              </div>

              {/* Touched Artifacts */}
              <div class="rounded-2xl border border-v2-border-border-muted/75 bg-v2-background-bg-base p-3.5">
                <div class="flex items-center gap-1.5">
                  <FileCodeIcon class="size-3.5 shrink-0 text-v2-text-text-muted" />
                  <span class="miao-kicker text-v2-text-text-faint">{desktop.t("inspector.artifacts")}</span>
                </div>
                <Show
                  when={props.artifacts.length > 0}
                  fallback={
                    <p class="mt-2 text-11-regular text-v2-text-text-faint">{desktop.t("inspector.noArtifacts")}</p>
                  }
                >
                  <div class="mt-2 flex flex-col gap-1.5">
                    <For each={props.artifacts}>
                      {(artifact) => (
                        <div class="flex items-center justify-between gap-2 rounded-xl border border-v2-border-border-muted/70 bg-v2-background-bg-deep/70 px-2.5 py-1.5">
                          <div class="flex min-w-0 items-center gap-2">
                            <FileCodeIcon class="size-3.5 shrink-0 text-v2-text-text-muted" />
                            <div class="min-w-0">
                              <div class="truncate font-mono text-[11px] text-v2-text-text-base">{artifact.path}</div>
                              <div class="text-[11px] text-v2-text-text-faint">{artifact.action}</div>
                            </div>
                          </div>
                          <div class="flex shrink-0 items-center gap-1">
                            <Show when={props.onPreviewPath && detectPreviewKind(artifact.path)}>
                              <button
                                type="button"
                                class="miao-press rounded-md border border-v2-border-border-muted px-1.5 py-0.5 text-[10px] font-medium text-v2-text-text-muted hover:bg-v2-background-bg-layer-01 hover:text-v2-text-text-base"
                                onClick={() => props.onPreviewPath?.(resolveFilePath(props.workspace, artifact.path))}
                              >
                                {desktop.t("preview.button")}
                              </button>
                            </Show>
                            <button
                              type="button"
                              class="miao-press inline-flex size-6 shrink-0 items-center justify-center rounded-md text-v2-text-text-muted hover:bg-v2-background-bg-layer-01 hover:text-v2-text-text-base"
                              title={desktop.t("inspector.openFile")}
                              onClick={() => props.onOpenPath(resolveFilePath(props.workspace, artifact.path))}
                            >
                              <ExternalLinkIcon class="size-3" />
                            </button>
                          </div>
                        </div>
                      )}
                    </For>
                  </div>
                </Show>
              </div>

              {/* Background Jobs & Subagents */}
              <div class="rounded-2xl border border-v2-border-border-muted/75 bg-v2-background-bg-base p-3.5">
                <div class="flex items-center justify-between gap-2">
                  <div class="flex items-center gap-1.5">
                    <CpuIcon class="size-3.5 shrink-0 text-v2-text-text-muted" />
                    <span class="miao-kicker text-v2-text-text-faint">{desktop.t("inspector.jobs")}</span>
                  </div>
                  <Show when={(props.jobs?.jobs?.some(isJobActive) ?? false) && props.onStopAllJobs}>
                    <button
                      type="button"
                      class="miao-press inline-flex items-center gap-1 rounded-lg border border-v2-border-border-muted/80 px-2 py-0.5 text-[11px] font-medium miao-rust-text hover:bg-v2-background-bg-layer-01"
                      onClick={() => void props.onStopAllJobs?.()}
                    >
                      <StopIcon class="size-2.5 shrink-0" />
                      <span>{desktop.t("inspector.stopAllJobs")}</span>
                    </button>
                  </Show>
                </div>
                <Show
                  when={(props.jobs?.jobs?.length ?? 0) + subagentCards().length > 0}
                  fallback={
                    <p class="mt-2 text-11-regular text-v2-text-text-faint">{desktop.t("inspector.noJobs")}</p>
                  }
                >
                  <div class="mt-2 flex flex-col gap-1.5">
                    <For each={props.jobs?.jobs ?? []}>
                      {(job) => {
                        const jobId = () => (typeof job.id === "string" ? job.id : undefined)
                        const stateLabel = () => String(job.state ?? job.status ?? "active")
                        const active = () => isJobActive(job)
                        return (
                          <div class="flex items-center justify-between gap-2 rounded-xl border border-v2-border-border-muted/70 bg-v2-background-bg-deep/75 px-2.5 py-2 font-mono text-[11px]">
                            <div class="min-w-0 flex-1">
                              <div class="truncate text-v2-text-text-base">
                                {String(job.command ?? job.id ?? "job")}
                              </div>
                              <div class="mt-0.5 flex items-center gap-1.5">
                                <span
                                  class="rounded px-1.5 py-0.5 text-[10px]"
                                  classList={{
                                    "miao-accent-pill": active(),
                                    "bg-v2-background-bg-layer-01 text-v2-text-text-faint": !active(),
                                  }}
                                >
                                  {stateLabel()}
                                </span>
                                <Show when={job.id && job.command}>
                                  <span class="truncate text-[10px] text-v2-text-text-faint">{String(job.id)}</span>
                                </Show>
                              </div>
                            </div>
                            <Show when={active() && jobId() && props.onCancelJob}>
                              <button
                                type="button"
                                class="miao-press inline-flex shrink-0 items-center gap-1 rounded-lg border border-v2-border-border-muted px-2 py-1 text-[11px] miao-rust-text hover:bg-v2-background-bg-layer-01"
                                onClick={() => void props.onCancelJob?.(jobId()!)}
                              >
                                <StopIcon class="size-2.5 shrink-0" />
                                <span>{desktop.t("inspector.stopJob")}</span>
                              </button>
                            </Show>
                          </div>
                        )
                      }}
                    </For>
                    <For each={subagentCards()}>
                      {(card) => (
                        <div class="rounded-xl border border-v2-border-border-muted/70 bg-v2-background-bg-deep/75 p-2.5">
                          <div class="flex items-center justify-between gap-2 font-mono text-[11px]">
                            <div class="min-w-0 flex-1">
                              <div class="flex items-center gap-1.5">
                                <span class="truncate text-v2-text-text-base">{card.title}</span>
                                <Show when={card.agent}>
                                  <span class="rounded bg-v2-background-bg-layer-02 px-1 py-0.5 text-[9.5px] text-v2-text-text-muted">
                                    {card.agent}
                                  </span>
                                </Show>
                              </div>
                              <Show when={card.totalTokens > 0 || card.recentTools.length > 0}>
                                <div class="mt-0.5 flex flex-wrap items-center gap-1.5 text-[10px] text-v2-text-text-faint">
                                  <Show when={card.totalTokens > 0}>
                                    <span>{compactTokens(card.totalTokens)} tok</span>
                                  </Show>
                                  <For each={card.recentTools}>
                                    {(tool) => <span>· {tool.name}</span>}
                                  </For>
                                </div>
                              </Show>
                            </div>
                            <div class="flex shrink-0 items-center gap-1">
                              <span
                                class="rounded px-1.5 py-0.5 text-[10px]"
                                classList={{
                                  "miao-accent-pill": card.status === "busy",
                                  "miao-rust-pill": card.status === "stalled",
                                  "bg-v2-background-bg-layer-01 text-v2-text-text-faint": card.status === "idle",
                                }}
                              >
                                {card.status === "busy"
                                  ? desktop.t("subagent.running")
                                  : card.status === "stalled"
                                    ? desktop.t("subagent.stalled")
                                    : desktop.t("subagent.idle")}
                              </span>
                              <Show when={props.onOpenChildSession}>
                                <button
                                  type="button"
                                  class="miao-press rounded-md border border-v2-border-border-muted px-1.5 py-0.5 text-[10px] text-v2-text-text-muted hover:bg-v2-background-bg-layer-01 hover:text-v2-text-text-base"
                                  onClick={() => props.onOpenChildSession?.(card.sessionId)}
                                >
                                  {desktop.t("subagent.inspect")}
                                </button>
                              </Show>
                              <Show when={card.status !== "idle" && props.onCancelChild}>
                                <button
                                  type="button"
                                  class="miao-press inline-flex items-center gap-1 rounded-md border border-v2-border-border-muted px-1.5 py-0.5 text-[10px] miao-rust-text hover:bg-v2-background-bg-layer-01"
                                  onClick={() => void props.onCancelChild?.(card.sessionId)}
                                >
                                  <StopIcon class="size-2.5" />
                                </button>
                              </Show>
                            </div>
                          </div>
                          <Show when={props.onFollowUpChild}>
                            <div class="mt-2 flex items-center gap-1.5">
                              <input
                                type="text"
                                class="min-w-0 flex-1 rounded-lg border border-v2-border-border-muted bg-v2-background-bg-base px-2 py-1 text-[11px] outline-none placeholder:text-v2-text-text-faint focus:border-v2-border-border-strong"
                                placeholder={desktop.t("subagent.followUpPlaceholder")}
                                value={subagentDrafts()[card.sessionId] ?? ""}
                                disabled={subagentBusyId() === card.sessionId}
                                onInput={(event) =>
                                  setSubagentDrafts((prev) => ({
                                    ...prev,
                                    [card.sessionId]: event.currentTarget.value,
                                  }))
                                }
                                onKeyDown={(event) => {
                                  if (event.key === "Enter") {
                                    event.preventDefault()
                                    void sendSubagentFollowUp(card)
                                  }
                                }}
                              />
                              <button
                                type="button"
                                disabled={
                                  subagentBusyId() === card.sessionId ||
                                  !(subagentDrafts()[card.sessionId] ?? "").trim()
                                }
                                class="miao-press inline-flex items-center gap-1 rounded-lg miao-accent-bg px-2 py-1 text-[10.5px] font-medium text-white hover:opacity-90 disabled:opacity-40"
                                onClick={() => void sendSubagentFollowUp(card)}
                              >
                                <SendIcon class="size-2.5" />
                                <span>{desktop.t("subagent.send")}</span>
                              </button>
                            </div>
                          </Show>
                        </div>
                      )}
                    </For>
                  </div>
                </Show>
              </div>
            </div>
          </Show>
        </div>
      </div>

      <Show when={savingsModalOpen()}>
        <div
          class="fixed inset-0 z-50 flex items-center justify-center bg-black/45 p-4 backdrop-blur-[2px]"
          onClick={() => setSavingsModalOpen(false)}
        >
          <div
            class="w-full max-w-[680px] rounded-2xl border border-v2-border-border-muted bg-v2-background-bg-base p-4 shadow-2xl"
            onClick={(event) => event.stopPropagation()}
          >
            <div class="flex items-start justify-between gap-3">
              <div>
                <h3 class="text-14-medium text-v2-text-text-base">{desktop.t("savingsCard.title")}</h3>
                <p class="mt-0.5 text-11-regular text-v2-text-text-faint">{desktop.t("savingsCard.subtitle")}</p>
              </div>
              <button
                type="button"
                class="miao-press inline-flex size-7 items-center justify-center rounded-lg text-v2-text-text-faint hover:bg-v2-background-bg-layer-01 hover:text-v2-text-text-base"
                onClick={() => setSavingsModalOpen(false)}
              >
                <XIcon class="size-4" />
              </button>
            </div>
            <div class="mt-3 overflow-hidden rounded-xl border border-v2-border-border-muted/70 bg-v2-background-bg-deep/60 p-2">
              <img
                src={svgToDataUrl(savingsCardSvg())}
                alt={desktop.t("savingsCard.title")}
                class="block h-auto w-full rounded-lg"
              />
            </div>
            <div class="mt-3 flex flex-wrap items-center justify-between gap-2">
              <div class="text-11-regular miao-accent-text">{savingsNotice() ?? ""}</div>
              <div class="flex items-center gap-2">
                <button
                  type="button"
                  disabled={savingsBusy()}
                  class="miao-press rounded-xl border border-v2-border-border-muted px-3 py-1.5 text-12-medium text-v2-text-text-base hover:bg-v2-background-bg-layer-01 disabled:opacity-45"
                  onClick={() => void downloadSavingsPng()}
                >
                  {desktop.t("savingsCard.downloadPng")}
                </button>
                <button
                  type="button"
                  disabled={savingsBusy()}
                  class="miao-press rounded-xl miao-accent-bg px-3.5 py-1.5 text-12-medium text-white hover:opacity-90 disabled:opacity-45"
                  onClick={() => void copySavingsPng()}
                >
                  {desktop.t("savingsCard.copyPng")}
                </button>
              </div>
            </div>
          </div>
        </div>
      </Show>
    </aside>
  )
}

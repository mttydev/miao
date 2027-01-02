import {
  createEngineReader,
  type EngineChildSession,
  type EngineCronRow,
  type EngineEvent,
  type EngineHourlyUsage,
  type EngineModelRow,
  type EnginePendingInput,
  type EnginePlanQuota,
  type EngineProviderCatalogRow,
  type EngineRaceInfo,
  type EngineRecoveryCall,
  type EngineRevertPreview,
  type EngineSessionState,
  type EngineSessionStateDocument,
  type EngineSessionSummary,
  type EngineVcsDiff,
  type EngineVcsStatus,
  type EngineWorktree,
  progressDeltaText,
  progressReasoningDeltaText,
  useLanguage,
} from "@miao/app"
import { Markdown } from "@miao/session-ui/markdown"
import { useTheme } from "@miao/ui/theme/context"
import { Icon } from "@miao/ui/v2/icon"
import { MenuV2 } from "@miao/ui/v2/menu-v2"
import { For, Index, Show, batch, createEffect, createMemo, createSignal, onCleanup, onMount } from "solid-js"
import {
  deriveSessionView,
  type AttachmentPreview,
  type PendingApproval,
  type PendingQuestion,
  type ToolCallEntry,
} from "./events"
import {
  buildSelectableAcpAgents,
  createAcpExternalSession,
  extractAcpModelChoices,
  guardrailToAcpCeiling,
  loadAcpExternalSessions,
  loadAcpModelPrefs,
  resolveAcpModelLabel,
  resolveAcpThoughtLabel,
  saveAcpExternalSessions,
  saveAcpModelPrefs,
  type AcpAgentRuntimeMeta,
  type AcpExternalSession,
  type AcpModelPreference,
  type AcpSelectableAgent,
} from "./acp-sessions"
import { hasCachedTranscript, shouldShowWelcome } from "./welcome-state"

// Only play the welcome entrance rise-in once per app window lifetime so
// workspace switches, engine reloads, or returning to a draft never double-flash.
let welcomeHeroAnimated = false
import { buildCreatorModePrompt } from "./creator-widgets"
import {
  deriveLiveActivityBanner,
  extractLiveProgressUpdate,
  type LiveProgressPhase,
} from "./live-activity"
import {
  automationPresets,
  clearLegacyAutomations,
  formatCronHumanLabel,
  formatNextOccurrence,
  formatScheduleLabel,
  isValidFiveFieldCron,
  loadAutomations,
  scheduleToCronExpression,
  type AutomationSchedule,
  type WorkspaceAutomation,
} from "./automations"
import { buildHandoffPrompt, rankHandoffCandidates, type HandoffCandidate } from "./model-handoff"
import { parseDocumentPreviewFromBase64, type DocumentPreview } from "./doc-preview"
import { DocumentPreviewModal } from "./doc-preview-modal"
import {
  buildLargePasteSpec,
  createLocalVoiceController,
  findTimelineMatches,
  formatByteSize,
  shouldConvertPasteToBlob,
  type LocalVoiceController,
} from "./composer-powerups"
import { TerminalDrawer } from "./terminal-drawer"
import { BrowserPreviewPanel } from "./browser-preview-panel"
import { DeliveryProofModal } from "./delivery-proof-modal"
import { BranchRaceModal } from "./branch-race-modal"
import { loadWorkspaceVerifyCommand } from "./verify-loop"
import { SessionHandoffModal } from "./session-handoff-modal"
import {
  buildRestoredSessionPrompt,
  clampHandoffPayload,
  sealHandoffBundle,
  type HandoffMessage,
} from "./session-handoff"
import { normalizeWorktreeName } from "./git-workflow"
import {
  buildResumeInCliCommand,
  buildResumeInMttyCommand,
  formatWindowTitle,
  guardrailToEngineSettings,
  parseGuardrailTier,
  resolveGuardrailTier,
  type GuardrailTier,
} from "./guardrail"
import {
  buildGenerateWorkspaceDocPrompt,
  workspaceDocRelativePath,
  workspaceDocTemplate,
  type WorkspaceDocContent,
  type WorkspaceDocKind,
} from "./workspace-memory"
import { isNearBottom, shouldFollowBottom } from "./scroll-follow"
import { useDesktopText, type DesktopTextKey } from "./i18n"
import {
  AlertCircleIcon,
  ArrowUpRightIcon,
  BrainIcon,
  CheckCircleIcon,
  ChevronDownIcon,
  ChevronRightIcon,
  ClockIcon,
  CommandIcon,
  CompassIcon,
  FileCodeIcon,
  FolderIcon,
  ForkIcon,
  GitBranchIcon,
  GlobeIcon,
  HistoryIcon,
  KeyIcon,
  LayersIcon,
  ListChecksIcon,
  MiaoCatIcon,
  MicIcon,
  MonitorIcon,
  MoonIcon,
  PaperclipIcon,
  PinIcon,
  ProviderIcon,
  RefreshIcon,
  RepeatIcon,
  SendIcon,
  SettingsIcon,
  ShieldIcon,
  SidebarLeftIcon,
  SidebarRightIcon,
  SparklesIcon,
  StopIcon,
  SunIcon,
  TerminalIcon,
  TrashIcon,
  WalletIcon,
  WrenchIcon,
  XIcon,
  ZapIcon,
} from "./icons"
import {
  AttachmentError,
  IMAGE_INPUT_MAX_BYTES,
  IMAGE_MAX_BASE64_BYTES,
  MAX_ATTACHMENTS,
  MAX_LOCAL_ATTACHMENT_BYTES,
  OFFICE_EXTRACT_MAX_BYTES,
  TOTAL_INLINE_BASE64_BYTES,
  attachmentBatchError,
  base64ByteLength,
  classifyDesktopAttachment,
  composePromptWithLocalAttachments,
  extractOfficeText,
  inferAttachmentMime,
  isExtractableOfficeMime,
  isInlineImageMime,
  splitLocalAttachmentsFromPrompt,
  utf8ToBase64,
  type DesktopAttachment,
} from "./attachments"
import { normalizeImageAttachment } from "./image-attachment"
import { createImeGuard } from "./ime"
import { collectNeedsYouItems } from "./needs-you"
import type { CloseBehavior } from "./close-behavior"
import { InspectorPanel, type InspectorTab, type ShellExecutionResult } from "./inspector"
import { countOpenTodos, extractSessionTodos } from "./inspector-usage"
import {
  buildSessionReferenceSnapshot,
  composePromptWithMentions,
  extractActiveMentionQuery,
  parseWorkspaceFileList,
  rankMentionCandidates,
  removeMentionTrigger,
  type ContextMention,
} from "./mentions"
import {
  buildGoalResumePrompt,
  deriveSessionGoalState,
  loadAutoResumeEnabled,
  saveAutoResumeEnabled,
} from "./goal-resume"
import {
  bindingFromCatalogRow,
  bindingFromValue,
  loadLastModel,
  loadModelHistory,
  mergeHistoryFromHourlyModels,
  removeModelFromHistory,
  resolveCatalogMatch,
  rowValue,
  saveLastModel,
  saveModelHistory,
  splitProviderAndModel,
  upsertModelHistory,
  type StoredModelBinding,
} from "./model-store"
import {
  ApprovalCard,
  CheckpointRevertDialog,
  CommandPalette,
  ImageLightbox,
  ModelPickerDialog,
  QuestionCard,
  type PaletteCommand,
} from "./overlays"
import {
  GROUP_COLORS,
  assignSessionToGroup,
  createSessionGroup,
  deleteSessionGroup,
  groupColorDot,
  isExternalSyncedSession,
  loadSessionGroupState,
  renameSessionGroup,
  saveSessionGroupState,
  toggleGroupCollapsed,
  toggleSectionCollapsed,
  type SessionGroup,
  type SessionGroupColor,
  type SessionGroupState,
  type SidebarGroupMode,
} from "./session-groups"
import {
  formatSessionTimestamp,
  initialSessionTitle,
  isEmptyDraftSession,
  isSessionToday,
  matchSessionToResume,
  resolveSessionDisplayTitle,
} from "./session-list"
import { ProvidersModal, type MiaoAccountStatus, type ProviderBridge } from "./providers-modal"
import {
  SettingsModal,
  type DesktopAppInfo,
  type DesktopRemoteControlStatus,
  type DesktopUpdateCheck,
  type SettingsTab,
} from "./settings-modal"
import {
  getMiaoPricingWindow,
  isMiaoWalletDepleted,
  isQuotaExhaustedMessage,
  pickAutoSyncedWalletModel,
  readCachedMiaoWallet,
  summarizeMiaoWallet,
  writeCachedMiaoWallet,
} from "./wallet"

const isMac = navigator.userAgent.includes("Macintosh")
const isWindows = navigator.userAgent.includes("Windows")
const EFFORT_STORAGE_KEY = "miao.desktop.effort.v1"

function loadRememberedEffort(): string | undefined {
  try {
    const raw = window.localStorage.getItem(EFFORT_STORAGE_KEY)?.trim()
    return raw || undefined
  } catch {
    return undefined
  }
}

function rememberEffort(variant: string | undefined) {
  try {
    if (variant) {
      window.localStorage.setItem(EFFORT_STORAGE_KEY, variant)
    } else {
      window.localStorage.removeItem(EFFORT_STORAGE_KEY)
    }
  } catch {}
}

const RECENT_WORKSPACES_KEY = "miao.desktop.recentWorkspaces"
const SIDEBAR_OPEN_KEY = "miao.desktop.sidebarOpen"
const INSPECTOR_OPEN_KEY = "miao.desktop.inspectorOpen"
const NOTIFY_ENABLED_KEY = "miao.desktop.notifications.v1"

function readStoredBool(key: string, fallback: boolean): boolean {
  try {
    const raw = localStorage.getItem(key)
    if (raw === "true") return true
    if (raw === "false") return false
  } catch {}
  return fallback
}

function writeStoredBool(key: string, value: boolean) {
  try {
    localStorage.setItem(key, value ? "true" : "false")
  } catch {}
}

const STARTER_KEYS: DesktopTextKey[] = [
  "starter.review",
  "starter.tests",
  "starter.arch",
  "starter.plan",
]

const SLASH_COMMANDS = [
  { name: "/new", descZh: "新建任务会话", descEn: "Create a new task session" },
  { name: "/resume", descZh: "搜索并恢复历史会话", descEn: "Search and resume a previous session" },
  { name: "/clear", descZh: "清空当前会话上下文", descEn: "Clear current session context" },
  { name: "/compact", descZh: "压缩当前会话历史", descEn: "Compact conversation history" },
  { name: "/fork", descZh: "派生一个新会话分支", descEn: "Fork this session into a new branch" },
  { name: "/plan", descZh: "切换到只读规划模式", descEn: "Switch to read-only Plan mode" },
  { name: "/build", descZh: "切换到构建执行模式", descEn: "Switch to Build mode" },
  { name: "/create", descZh: "用自然语言生成沙箱工作区小工具", descEn: "Generate a sandboxed workspace widget" },
] as const

const basenameOf = (path?: string) => {
  if (!path) return ""
  const normalized = path.replace(/[\\/]+$/, "")
  const parts = normalized.split(/[\\/]/)
  return parts[parts.length - 1] || normalized
}

const normalizeWorkspacePath = (path?: string) => {
  if (!path) return ""
  const stripped = path.replace(/^\\\\\?\\/, "")
  const trimmed = stripped.length > 3 ? stripped.replace(/[\\/]+$/, "") : stripped
  return isWindows ? trimmed.toLowerCase() : trimmed
}

const sameWorkspacePath = (a?: string, b?: string) =>
  Boolean(a && b) && normalizeWorkspacePath(a) === normalizeWorkspacePath(b)

function readRecentWorkspaces(): string[] {
  try {
    const raw = localStorage.getItem(RECENT_WORKSPACES_KEY)
    const parsed = raw ? JSON.parse(raw) : []
    return Array.isArray(parsed) ? parsed.filter((item): item is string => typeof item === "string" && item.length > 0) : []
  } catch {
    return []
  }
}

function rememberWorkspace(path: string | undefined): string[] {
  const current = readRecentWorkspaces()
  if (!path) return current
  const next = [path, ...current.filter((item) => item !== path)].slice(0, 8)
  try {
    localStorage.setItem(RECENT_WORKSPACES_KEY, JSON.stringify(next))
  } catch {}
  return next
}

function CopyButton(props: { text: string }) {
  const language = useLanguage()
  const [copied, setCopied] = createSignal(false)
  return (
    <button
      type="button"
      class="mt-1 inline-flex items-center gap-1 text-10-regular text-v2-text-text-faint opacity-0 transition-opacity hover:text-v2-text-text-base group-hover:opacity-100 focus:opacity-100"
      onClick={() => {
        void navigator.clipboard.writeText(props.text).then(() => {
          setCopied(true)
          setTimeout(() => setCopied(false), 1500)
        })
      }}
    >
      <Icon name="outline-copy" size="small" />
      {copied() ? language.t("desktop.surface.action.copied") : language.t("desktop.surface.action.copy")}
    </button>
  )
}

function ThinkingBlock(props: { text: string; live?: boolean }) {
  const desktop = useDesktopText()
  const [open, setOpen] = createSignal(props.live === true)
  return (
    <div class="rounded-xl border border-v2-border-border-muted bg-v2-background-bg-layer-01/70">
      <button
        type="button"
        class="flex w-full items-center gap-2 px-3 py-2 text-left text-11-medium text-v2-text-text-muted hover:text-v2-text-text-base"
        onClick={() => setOpen((value) => !value)}
      >
        <BrainIcon class={`size-3.5 shrink-0 ${props.live ? "animate-pulse miao-accent-text" : ""}`} />
        <span>{props.live ? desktop.t("timeline.thinkingLive") : desktop.t("timeline.thinking")}</span>
        <span class="min-w-0 flex-1 truncate text-10-regular text-v2-text-text-faint">
          {!open() ? props.text.replace(/\s+/g, " ").slice(0, 90) : ""}
        </span>
        {open() ? <ChevronDownIcon class="size-3.5 shrink-0" /> : <ChevronRightIcon class="size-3.5 shrink-0" />}
      </button>
      <Show when={open()}>
        <div class="border-t border-v2-border-border-muted px-3 py-2.5 text-12-regular leading-relaxed text-v2-text-text-muted whitespace-pre-wrap">
          {props.text}
        </div>
      </Show>
    </div>
  )
}

function ToolCallRow(props: { call: ToolCallEntry; onInspectPath: (path: string) => void }) {
  const desktop = useDesktopText()
  const [expanded, setExpanded] = createSignal(false)
  const [copied, setCopied] = createSignal(false)

  const icon = () => {
    if (props.call.kind === "terminal") return <TerminalIcon class="size-3.5 shrink-0 text-v2-text-text-muted" />
    if (props.call.kind === "edit" || props.call.kind === "read") return <FileCodeIcon class="size-3.5 shrink-0 text-v2-text-text-muted" />
    return <WrenchIcon class="size-3.5 shrink-0 text-v2-text-text-muted" />
  }

  const hasDetails = () => Boolean(props.call.output !== undefined || props.call.input !== undefined || props.call.resource)

  return (
    <div class="rounded-lg border border-v2-border-border-muted bg-v2-background-bg-base">
      <button
        type="button"
        class="flex w-full items-center gap-2 px-2.5 py-1.5 text-left text-11-regular transition-colors hover:bg-v2-background-bg-layer-01"
        onClick={() => hasDetails() && setExpanded((value) => !value)}
      >
        {icon()}
        <span class="shrink-0 font-mono text-11-medium text-v2-text-text-base">{props.call.tool}</span>
        <Show when={props.call.resource}>
          <span class="min-w-0 flex-1 truncate font-mono text-11-regular text-v2-text-text-muted">
            {props.call.resource}
          </span>
        </Show>
        <Show when={props.call.kind === "edit" && props.call.resource}>
          <span
            role="button"
            tabIndex={0}
            class="shrink-0 rounded border border-v2-border-border-muted px-1.5 py-0.5 text-[10px] text-v2-text-text-muted hover:bg-v2-background-bg-layer-02 hover:text-v2-text-text-base"
            onClick={(event) => {
              event.stopPropagation()
              props.onInspectPath(props.call.resource)
            }}
          >
            Diff
          </span>
        </Show>
        <Show when={props.call.status === "running"}>
          <span class="size-2 shrink-0 animate-pulse rounded-full miao-accent-bg" />
        </Show>
        <Show when={props.call.status === "done"}>
          <CheckCircleIcon class="size-3.5 shrink-0 miao-accent-text" />
        </Show>
        <Show when={props.call.status === "error"}>
          <AlertCircleIcon class="size-3.5 shrink-0 miao-rust-text" />
        </Show>
        <Show when={hasDetails()}>
          {expanded() ? <ChevronDownIcon class="size-3 shrink-0 text-v2-text-text-faint" /> : <ChevronRightIcon class="size-3 shrink-0 text-v2-text-text-faint" />}
        </Show>
      </button>
      <Show when={expanded() && hasDetails()}>
        <div class="border-t border-v2-border-border-muted bg-v2-background-bg-deep p-2.5">
          <Show when={props.call.kind === "terminal" && props.call.resource}>
            <pre class="mb-2 max-h-28 overflow-auto whitespace-pre-wrap break-words rounded-md bg-v2-background-bg-layer-01 px-2 py-1.5 font-mono text-[11px] text-v2-text-text-muted">
              $ {props.call.resource}
            </pre>
          </Show>
          <Show when={props.call.output !== undefined}>
            <div class="mb-1 flex items-center justify-between text-[10px] text-v2-text-text-faint">
              <span>{desktop.t("timeline.output")}</span>
              <Show when={props.call.output}>
                {(out) => (
                  <button
                    type="button"
                    class="hover:text-v2-text-text-base"
                    onClick={() => {
                      void navigator.clipboard.writeText(out()).then(() => {
                        setCopied(true)
                        setTimeout(() => setCopied(false), 1200)
                      })
                    }}
                  >
                    {copied() ? "OK" : "Copy"}
                  </button>
                )}
              </Show>
            </div>
            <pre
              class="max-h-60 overflow-auto whitespace-pre-wrap break-words rounded-md bg-v2-background-bg-layer-01 p-2 font-mono text-[11px] leading-relaxed"
              classList={{
                "miao-rust-text": props.call.isError,
                "text-v2-text-text-base": !props.call.isError,
              }}
            >
              {props.call.output || desktop.t("timeline.emptyOutput")}
            </pre>
          </Show>
          <Show when={props.call.output === undefined && props.call.input !== undefined}>
            <div class="mb-1 text-[10px] text-v2-text-text-faint">{desktop.t("timeline.input")}</div>
            <pre class="max-h-44 overflow-auto whitespace-pre-wrap break-words rounded-md bg-v2-background-bg-layer-01 p-2 font-mono text-[11px] leading-relaxed text-v2-text-text-muted">
              {typeof props.call.input === "string" ? props.call.input : JSON.stringify(props.call.input, null, 2)}
            </pre>
          </Show>
        </div>
      </Show>
    </div>
  )
}

function ToolGroupCard(props: { calls: ToolCallEntry[]; onInspectPath: (path: string) => void }) {
  const desktop = useDesktopText()
  const anyRunning = () => props.calls.some((call) => call.status === "running")
  const anyError = () => props.calls.some((call) => call.status === "error")
  const [open, setOpen] = createSignal(false)
  const activeCall = () => props.calls.find((call) => call.status === "running")
  const summaryTools = () => Array.from(new Set(props.calls.map((call) => call.tool))).slice(0, 3).join(", ")

  return (
    <Show
      when={props.calls.length > 1}
      fallback={
        <Show when={props.calls[0]}>
          {(single) => <ToolCallRow call={single()} onInspectPath={props.onInspectPath} />}
        </Show>
      }
    >
      <div class="rounded-xl border border-v2-border-border-muted bg-v2-background-bg-layer-01/60">
        <button
          type="button"
          class="flex w-full items-center gap-2 px-3 py-2 text-left text-11-medium text-v2-text-text-muted hover:text-v2-text-text-base"
          onClick={() => setOpen((value) => !value)}
        >
          <Show
            when={anyRunning()}
            fallback={
              anyError() ? (
                <AlertCircleIcon class="size-3.5 shrink-0 miao-rust-text" />
              ) : (
                <CheckCircleIcon class="size-3.5 shrink-0 miao-accent-text" />
              )
            }
          >
            <span class="size-2 shrink-0 animate-pulse rounded-full miao-accent-bg" />
          </Show>
          <span>
            {activeCall()
              ? desktop.t("timeline.runningAction", { tool: activeCall()!.tool })
              : desktop.t("timeline.actions", { count: props.calls.length })}
          </span>
          <span class="min-w-0 flex-1 truncate text-10-regular text-v2-text-text-faint">{summaryTools()}</span>
          {open() ? <ChevronDownIcon class="size-3.5 shrink-0" /> : <ChevronRightIcon class="size-3.5 shrink-0" />}
        </button>
        <Show when={open()}>
          <div class="flex flex-col gap-1.5 border-t border-v2-border-border-muted p-2">
            <For each={props.calls}>
              {(call) => <ToolCallRow call={call} onInspectPath={props.onInspectPath} />}
            </For>
          </div>
        </Show>
      </div>
    </Show>
  )
}

export function SessionSurface(props: {
  url: string
  token: string
  workspace?: string
  initialSessionId?: string
  initialProvidersOpen?: boolean
  onConsumeInitialProvidersOpen?: () => void
  providerBridge: ProviderBridge
  appInfo?: DesktopAppInfo
  switchingWorkspace?: boolean
  workspaceError?: string
  onClearWorkspaceError?: () => void
  onPickWorkspace: (sessionId?: string) => void
  onSelectWorkspace: (path?: string, sessionId?: string) => void
  onActivateSessionWorkspace: (path: string, sessionId: string) => void
  onReloadEngine?: (sessionId?: string, keepProviders?: boolean) => Promise<void>
  onOpenPath: (path: string) => void
  onPickAttachments?: () => Promise<DesktopAttachment[]>
  onSaveAttachment?: (name: string, dataBase64: string) => Promise<string>
  onReadFileBase64?: (path: string) => Promise<string>
  onLoadWorkspaceWidgets?: (workspace: string) => Promise<string[]>
  onReadWorkspaceDoc?: (workspace: string, kind: WorkspaceDocKind) => Promise<WorkspaceDocContent>
  onWriteWorkspaceDoc?: (workspace: string, kind: WorkspaceDocKind, content: string) => Promise<WorkspaceDocContent>
  onOpenConfigDir: () => void
  onCheckUpdate: () => Promise<DesktopUpdateCheck>
  onInstallUpdate: (downloadUrl: string) => Promise<void>
  onOpenExternal: (url: string) => void
  onGetRemoteControlStatus?: () => Promise<DesktopRemoteControlStatus>
  onSetRemoteControlEnabled?: (enabled: boolean) => Promise<DesktopRemoteControlStatus>
  onNotify?: (title: string, body?: string) => void
  closeBehavior?: CloseBehavior
  onChangeCloseBehavior?: (next: CloseBehavior) => void
}) {
  const reader = createEngineReader({ url: props.url, token: props.token })
  const language = useLanguage()
  const desktop = useDesktopText()
  const theme = useTheme()

  createEffect(() => {
    document.documentElement.lang = desktop.isZh() ? "zh-CN" : "en"
  })

  const [sessions, setSessions] = createSignal<EngineSessionSummary[]>([])
  const [liveUpdatedAt, setLiveUpdatedAt] = createSignal<Record<string, number>>({})
  const [sidebarFilter, setSidebarFilter] = createSignal<"all" | "pinned" | "archived">("all")
  const [selected, setSelected] = createSignal<string | undefined>(props.initialSessionId)
  const [state, setState] = createSignal<EngineSessionState>()
  const [events, setEvents] = createSignal<EngineEvent[]>([])
  const [loadingSession, setLoadingSession] = createSignal(Boolean(props.initialSessionId))
  const [playWelcomeHero, setPlayWelcomeHero] = createSignal(!welcomeHeroAnimated && !props.initialSessionId)
  if (!props.initialSessionId) welcomeHeroAnimated = true
  const [streamingText, setStreamingText] = createSignal("")
  const [streamingThinking, setStreamingThinking] = createSignal("")
  const [livePhase, setLivePhase] = createSignal<LiveProgressPhase>("idle")
  const [liveToolName, setLiveToolName] = createSignal<string | undefined>()
  const [liveToolArgBytes, setLiveToolArgBytes] = createSignal(0)
  const [liveToolOutputLine, setLiveToolOutputLine] = createSignal<string | undefined>()
  const [activityStartedAt, setActivityStartedAt] = createSignal<number | undefined>()
  const [activityNow, setActivityNow] = createSignal(Date.now())
  const resetLiveProgress = () => {
    setLivePhase("idle")
    setLiveToolName(undefined)
    setLiveToolArgBytes(0)
    setLiveToolOutputLine(undefined)
  }
  const [live, setLive] = createSignal(false)
  const [error, setError] = createSignal<string>()
  const [draft, setDraft] = createSignal("")
  const [cursorPos, setCursorPos] = createSignal(0)
  const [mentions, setMentions] = createSignal<ContextMention[]>([])
  const [mentionIndex, setMentionIndex] = createSignal(0)
  const [mentionDismissed, setMentionDismissed] = createSignal<string | undefined>()
  const [workspaceFiles, setWorkspaceFiles] = createSignal<string[]>([])
  const [workspaceFilesLoaded, setWorkspaceFilesLoaded] = createSignal(false)
  const [attached, setAttached] = createSignal<DesktopAttachment[]>([])
  const [busy, setBusy] = createSignal(false)
  const [actionBusy, setActionBusy] = createSignal(false)
  const [query, setQuery] = createSignal("")
  let sidebarSearchInput: HTMLInputElement | undefined
  const [dialog, setDialog] = createSignal<{ kind: "rename" | "delete"; session: EngineSessionSummary; title: string }>()
  const [catalog, setCatalog] = createSignal<EngineModelRow[]>([])
  const [providerCatalog, setProviderCatalog] = createSignal<EngineProviderCatalogRow[]>([])
  const [acpAgents, setAcpAgents] = createSignal<AcpSelectableAgent[]>([])
  const [selectedAcpAgentId, setSelectedAcpAgentId] = createSignal<string | undefined>()
  const [acpMenuOpen, setAcpMenuOpen] = createSignal(false)
  const [acpModelMenuOpen, setAcpModelMenuOpen] = createSignal(false)
  const [acpModelSearch, setAcpModelSearch] = createSignal("")
  const [acpThoughtMenuOpen, setAcpThoughtMenuOpen] = createSignal(false)
  const [acpProbeCache, setAcpProbeCache] = createSignal<Record<string, AcpAgentRuntimeMeta>>({})
  const [acpProbingAgentId, setAcpProbingAgentId] = createSignal<string | undefined>()
  const [acpQuotaLoading, setAcpQuotaLoading] = createSignal(false)
  const [acpModelPrefs, setAcpModelPrefsRaw] = createSignal<Record<string, AcpModelPreference>>(loadAcpModelPrefs())
  const [acpSessions, setAcpSessionsRaw] = createSignal<AcpExternalSession[]>(loadAcpExternalSessions())
  const [activeAcpSessionId, setActiveAcpSessionId] = createSignal<string | undefined>()
  const [activeAcpRunId, setActiveAcpRunId] = createSignal<string | undefined>()
  const setAcpSessions = (updater: (prev: AcpExternalSession[]) => AcpExternalSession[]) => {
    setAcpSessionsRaw((prev) => {
      const next = updater(prev)
      saveAcpExternalSessions(next)
      return next
    })
  }
  const updateAcpModelPref = (agentId: string, patch: Partial<AcpModelPreference>) => {
    setAcpModelPrefsRaw((prev) => {
      const next = { ...prev, [agentId]: { ...(prev[agentId] ?? {}), ...patch } }
      saveAcpModelPrefs(next)
      return next
    })
  }
  const activeAcpSession = () => acpSessions().find((item) => item.id === activeAcpSessionId())
  const selectedAcpAgent = () => {
    const id = activeAcpSession()?.agentId ?? selectedAcpAgentId()
    if (!id) return undefined
    return acpAgents().find((item) => item.id === id)
  }
  const availableAcpAgents = () => acpAgents().filter((item) => item.available)
  const isAcpRunning = () => Boolean(activeAcpRunId()) || Boolean(activeAcpSession()?.turns.some((turn) => turn.state === "running"))
  const activeAcpAgentMeta = () => {
    const id = selectedAcpAgent()?.id
    return id ? acpProbeCache()[id] : undefined
  }
  const activeAcpModelInfo = createMemo(() => extractAcpModelChoices(activeAcpAgentMeta()))
  const selectedAcpModelId = () => {
    const id = selectedAcpAgent()?.id
    if (!id) return undefined
    return activeAcpSession()?.model ?? acpModelPrefs()[id]?.model ?? activeAcpModelInfo().currentModel
  }
  const selectedAcpThoughtLevel = () => {
    const id = selectedAcpAgent()?.id
    if (!id) return undefined
    return (
      activeAcpSession()?.thoughtLevel ??
      acpModelPrefs()[id]?.thoughtLevel ??
      activeAcpModelInfo().thoughtOption?.current_value
    )
  }
  const selectedAcpModelLabel = () =>
    resolveAcpModelLabel(selectedAcpModelId(), activeAcpModelInfo().choices)
  const selectedAcpThoughtLabel = () =>
    resolveAcpThoughtLabel(selectedAcpThoughtLevel(), activeAcpModelInfo().thoughtOption)
  const filteredAcpModelChoices = createMemo(() => {
    const q = acpModelSearch().trim().toLowerCase()
    const choices = activeAcpModelInfo().choices
    if (!q) return choices
    return choices.filter(
      (item) =>
        item.name.toLowerCase().includes(q) ||
        item.id.toLowerCase().includes(q) ||
        (item.description?.toLowerCase().includes(q) ?? false),
    )
  })
  const ensureAcpAgentMeta = async (agentId: string, force = false) => {
    if (!force && acpProbeCache()[agentId]) return
    if (acpProbingAgentId() === agentId) return
    setAcpProbingAgentId(agentId)
    try {
      const res = await reader.acpProbe(agentId, props.workspace)
      if (!res.reachable) return
      setAcpProbeCache((prev) => ({
        ...prev,
        [agentId]: {
          models: res.models ?? [],
          currentModel: res.current_model ?? prev[agentId]?.currentModel,
          configOptions: res.config_options ?? [],
          tier: res.tier ?? prev[agentId]?.tier,
          planQuota: res.plan_quota ?? prev[agentId]?.planQuota,
          probedAt: Date.now(),
        },
      }))
      if (res.tier || res.honesty_matrix?.length) {
        setAcpSessions((prev) =>
          prev.map((item) => {
            if (item.agentId !== agentId) return item
            return {
              ...item,
              ...(res.tier ? { tier: res.tier } : {}),
              ...(!item.honestyMatrix?.length && res.honesty_matrix?.length
                ? { honestyMatrix: res.honesty_matrix }
                : {}),
            }
          }),
        )
      }
    } catch {
      // Probing models is best-effort and should not block chatting.
    } finally {
      setAcpProbingAgentId((curr) => (curr === agentId ? undefined : curr))
    }
  }
  const refreshAcpQuota = async (agentId: string) => {
    if (acpQuotaLoading()) return
    setAcpQuotaLoading(true)
    try {
      const res = await reader.acpQuota(agentId, props.workspace)
      if (!res.plan_quota) return
      setAcpProbeCache((prev) => {
        const prior = prev[agentId]
        return {
          ...prev,
          [agentId]: {
            models: prior?.models ?? [],
            currentModel: prior?.currentModel,
            configOptions: prior?.configOptions ?? [],
            tier: prior?.tier,
            planQuota: res.plan_quota ?? undefined,
            probedAt: prior?.probedAt ?? Date.now(),
          },
        }
      })
    } catch {
      // Quota refresh is best-effort.
    } finally {
      setAcpQuotaLoading(false)
    }
  }
  const selectAcpModel = (modelId: string) => {
    const agent = selectedAcpAgent()
    if (!agent) return
    updateAcpModelPref(agent.id, { model: modelId })
    const activeId = activeAcpSessionId()
    if (activeId) {
      setAcpSessions((prev) =>
        prev.map((item) => (item.id === activeId ? { ...item, model: modelId, updatedAt: Date.now() } : item)),
      )
    }
    setAcpModelMenuOpen(false)
    setAcpModelSearch("")
  }
  const selectAcpThoughtLevel = (level: string) => {
    const agent = selectedAcpAgent()
    if (!agent) return
    updateAcpModelPref(agent.id, { thoughtLevel: level })
    const activeId = activeAcpSessionId()
    if (activeId) {
      setAcpSessions((prev) =>
        prev.map((item) => (item.id === activeId ? { ...item, thoughtLevel: level, updatedAt: Date.now() } : item)),
      )
    }
    setAcpThoughtMenuOpen(false)
  }

  const renderAcpModelAndThoughtPickers = () => (
    <>
      <div class="relative">
        <button
          type="button"
          class="miao-press inline-flex h-7 max-w-[210px] items-center gap-1.5 rounded-lg border border-v2-border-border-muted/70 bg-v2-background-bg-deep/60 px-2.5 text-11-medium text-v2-text-text-base hover:border-v2-border-border-strong hover:bg-v2-background-bg-layer-01"
          title={
            desktop.isZh()
              ? `切换 ${selectedAcpAgent()?.label ?? "ACP"} 模型`
              : `Switch ${selectedAcpAgent()?.label ?? "ACP"} model`
          }
          onClick={() => {
            const id = selectedAcpAgent()?.id
            if (id && activeAcpModelInfo().choices.length === 0) {
              void ensureAcpAgentMeta(id)
            }
            setAcpModelSearch("")
            setAcpModelMenuOpen((v) => !v)
          }}
        >
          <SparklesIcon class="size-3 shrink-0 miao-accent-text opacity-90" />
          <span class="truncate">
            {selectedAcpModelLabel() ??
              (acpProbingAgentId() === selectedAcpAgent()?.id
                ? desktop.isZh()
                  ? "读取模型…"
                  : "Loading models…"
                : desktop.isZh()
                  ? "默认模型"
                  : "Default model")}
          </span>
          <ChevronDownIcon class="size-2.5 shrink-0 opacity-65" />
        </button>
        <Show when={acpModelMenuOpen()}>
          <div class="fixed inset-0 z-30" onClick={() => setAcpModelMenuOpen(false)} />
          <div class="miao-popover-enter absolute bottom-full left-0 z-40 mb-1.5 w-76 rounded-2xl border border-v2-border-border-muted bg-v2-background-bg-base p-1.5 shadow-xl">
            <div class="flex items-center justify-between gap-2 px-2 py-1">
              <div class="flex min-w-0 items-center gap-1.5">
                <span class="truncate text-[10.5px] font-medium text-v2-text-text-faint">
                  {selectedAcpAgent()?.label} · {desktop.isZh() ? "选择模型" : "Select Model"}
                </span>
                <Show when={activeAcpModelInfo().tier ?? activeAcpSession()?.tier}>
                  {(tier) => (
                    <span
                      class="shrink-0 rounded-full px-1.5 py-0.5 text-[9.5px] font-medium"
                      style={{ background: "rgba(16, 185, 129, 0.12)", color: "#059669" }}
                    >
                      {tier()}
                    </span>
                  )}
                </Show>
              </div>
              <button
                type="button"
                class="miao-press inline-flex size-5 shrink-0 items-center justify-center rounded-md text-v2-text-text-faint hover:bg-v2-background-bg-layer-01 hover:text-v2-text-text-base"
                title={desktop.isZh() ? "重新探测可用模型" : "Refresh available models"}
                onClick={() => {
                  const id = selectedAcpAgent()?.id
                  if (id) void ensureAcpAgentMeta(id, true)
                }}
              >
                <RefreshIcon class={`size-3 ${acpProbingAgentId() === selectedAcpAgent()?.id ? "animate-spin" : ""}`} />
              </button>
            </div>
            <Show when={activeAcpModelInfo().choices.length > 6}>
              <div class="px-1.5 pb-1.5">
                <input
                  type="text"
                  class="w-full rounded-lg border border-v2-border-border-muted/80 bg-v2-background-bg-deep/70 px-2 py-1 text-[11px] outline-none placeholder:text-v2-text-text-faint focus:border-v2-border-border-strong"
                  placeholder={desktop.isZh() ? "搜索模型…" : "Search models…"}
                  value={acpModelSearch()}
                  onInput={(event) => setAcpModelSearch(event.currentTarget.value)}
                />
              </div>
            </Show>
            <Show
              when={filteredAcpModelChoices().length > 0}
              fallback={
                <div class="px-2.5 py-3 text-center text-[11px] text-v2-text-text-faint">
                  {acpProbingAgentId() === selectedAcpAgent()?.id
                    ? desktop.isZh()
                      ? "正在从本地 CLI 获取模型列表…"
                      : "Discovering models from local CLI…"
                    : desktop.isZh()
                      ? "该代理未上报可选模型，将使用其默认模型。"
                      : "This agent did not advertise selectable models; its default will be used."}
                </div>
              }
            >
              <div class="max-h-64 overflow-y-auto">
                <For each={filteredAcpModelChoices()}>
                  {(choice) => {
                    const active = () => selectedAcpModelId() === choice.id
                    return (
                      <button
                        type="button"
                        class="flex w-full items-start justify-between gap-2 rounded-xl px-2.5 py-1.5 text-left hover:bg-v2-background-bg-layer-01"
                        classList={{ "bg-v2-background-bg-layer-01/75": active() }}
                        onClick={() => selectAcpModel(choice.id)}
                      >
                        <span class="min-w-0 flex-1">
                          <span
                            class="block truncate text-11-medium"
                            classList={{
                              "miao-accent-text": active(),
                              "text-v2-text-text-base": !active(),
                            }}
                          >
                            {choice.name}
                          </span>
                          <Show when={choice.id !== choice.name}>
                            <span class="block truncate font-mono text-[9.5px] text-v2-text-text-faint">{choice.id}</span>
                          </Show>
                          <Show when={choice.description}>
                            <span class="block truncate text-[10px] text-v2-text-text-faint">{choice.description}</span>
                          </Show>
                        </span>
                        <Show when={active()}>
                          <CheckCircleIcon class="mt-0.5 size-3 shrink-0 miao-accent-text" />
                        </Show>
                      </button>
                    )
                  }}
                </For>
              </div>
            </Show>
          </div>
        </Show>
      </div>

      <Show when={activeAcpModelInfo().thoughtOption}>
        {(thoughtOpt) => (
          <div class="relative">
            <button
              type="button"
              class="miao-press inline-flex h-7 items-center gap-1 rounded-lg border px-2 text-11-medium transition-colors"
              classList={{
                "miao-accent-border miao-accent-pill": Boolean(selectedAcpThoughtLevel()),
                "border-v2-border-border-muted/70 bg-v2-background-bg-deep/60 text-v2-text-text-muted hover:border-v2-border-border-strong hover:text-v2-text-text-base":
                  !selectedAcpThoughtLevel(),
              }}
              title={thoughtOpt().name}
              onClick={() => setAcpThoughtMenuOpen((v) => !v)}
            >
              <BrainIcon class="size-3 shrink-0 opacity-85" />
              <span>{selectedAcpThoughtLabel() ?? thoughtOpt().name}</span>
              <ChevronDownIcon class="size-2.5 shrink-0 opacity-65" />
            </button>
            <Show when={acpThoughtMenuOpen()}>
              <div class="fixed inset-0 z-30" onClick={() => setAcpThoughtMenuOpen(false)} />
              <div class="miao-popover-enter absolute bottom-full left-0 z-40 mb-1.5 min-w-[144px] rounded-xl border border-v2-border-border-muted bg-v2-background-bg-base p-1 shadow-xl">
                <div class="px-2 py-1 text-[10px] font-medium text-v2-text-text-faint">
                  {desktop.isZh() ? "思考强度" : thoughtOpt().name}
                </div>
                <For each={thoughtOpt().options}>
                  {(opt) => {
                    const active = () => selectedAcpThoughtLevel() === opt.value
                    return (
                      <button
                        type="button"
                        class="flex w-full items-center justify-between gap-2 rounded-lg px-2.5 py-1.5 text-left text-11-medium hover:bg-v2-background-bg-layer-01"
                        classList={{
                          "miao-accent-text bg-v2-background-bg-layer-01/70": active(),
                          "text-v2-text-text-base": !active(),
                        }}
                        onClick={() => selectAcpThoughtLevel(opt.value)}
                      >
                        <span>{opt.name}</span>
                        <Show when={active()}>
                          <CheckCircleIcon class="size-3 shrink-0 miao-accent-text" />
                        </Show>
                      </button>
                    )
                  }}
                </For>
              </div>
            </Show>
          </div>
        )}
      </Show>
    </>
  )
  let acpPollTimer: number | undefined
  const stopAcpPolling = () => {
    if (acpPollTimer !== undefined) {
      window.clearInterval(acpPollTimer)
      acpPollTimer = undefined
    }
  }
  const refreshAcpAgents = async () => {
    try {
      const data = await reader.acpList()
      setAcpAgents(buildSelectableAcpAgents(data))
    } catch {
      // External ACP listing is optional and should never block workspace startup.
    }
  }
  const cancelActiveAcpRun = async () => {
    const runId = activeAcpRunId()
    if (!runId) return
    try {
      await reader.acpRunCancel(runId)
    } catch (cause) {
      fail(cause)
    }
  }
  const deleteAcpSession = (sessionId: string) => {
    if (activeAcpSessionId() === sessionId) {
      void cancelActiveAcpRun()
      stopAcpPolling()
      setActiveAcpRunId(undefined)
      setActiveAcpSessionId(undefined)
    }
    setAcpSessions((prev) => prev.filter((item) => item.id !== sessionId))
  }
  const [miaoWallet, setMiaoWalletState] = createSignal<MiaoAccountStatus | undefined>(readCachedMiaoWallet())
  const setMiaoWallet = (next: MiaoAccountStatus | undefined) => {
    setMiaoWalletState(next)
    writeCachedMiaoWallet(next)
  }
  const [miaoWalletBusy, setMiaoWalletBusy] = createSignal(false)
  const [remoteControl, setRemoteControl] = createSignal<DesktopRemoteControlStatus>()
  const [remoteControlBusy, setRemoteControlBusy] = createSignal(false)
  const [pricingNow, setPricingNow] = createSignal(new Date())
  const pricingWindow = createMemo(() => getMiaoPricingWindow(pricingNow(), desktop.isZh()))
  const pricingTimer = window.setInterval(() => setPricingNow(new Date()), 30_000)
  onCleanup(() => window.clearInterval(pricingTimer))
  const [preferredModel, setPreferredModel] = createSignal<StoredModelBinding | undefined>(loadLastModel())
  const [modelHistory, setModelHistory] = createSignal<StoredModelBinding[]>(loadModelHistory())
  const initialGuardrail = (() => {
    try {
      return guardrailToEngineSettings(parseGuardrailTier(localStorage.getItem("miao.desktop.accessTier")))
    } catch {
      return guardrailToEngineSettings("ask")
    }
  })()
  const [mode, setMode] = createSignal<"build" | "plan">(initialGuardrail.mode)
  const [autoApprove, setAutoApprove] = createSignal(initialGuardrail.autoApprove)
  const [sandboxEnabled, setSandboxEnabled] = createSignal(initialGuardrail.sandbox)
  let guardrailSeq = 0
  let syncedAutoApprove: boolean | undefined
  const [guardrailMenuOpen, setGuardrailMenuOpen] = createSignal(false)
  const [ecosystemMenuOpen, setEcosystemMenuOpen] = createSignal(false)
  const [copiedCliCmd, setCopiedCliCmd] = createSignal(false)
  const [notifyEnabled, setNotifyEnabledRaw] = createSignal(readStoredBool(NOTIFY_ENABLED_KEY, true))
  const setNotifyEnabled = (next: boolean) => {
    setNotifyEnabledRaw(next)
    writeStoredBool(NOTIFY_ENABLED_KEY, next)
  }
  const [autoResume, setAutoResumeRaw] = createSignal(loadAutoResumeEnabled())
  const setAutoResume = (next: boolean) => {
    setAutoResumeRaw(next)
    saveAutoResumeEnabled(next)
  }
  const [recoveries, setRecoveries] = createSignal<EngineRecoveryCall[]>([])
  const [dismissedRecoveryKey, setDismissedRecoveryKey] = createSignal<string>()
  const autoResumedKeys = new Set<string>()
  const activeGuardrail = createMemo<GuardrailTier>(() =>
    resolveGuardrailTier(mode(), autoApprove(), sandboxEnabled()),
  )
  let ecosystemMenuRef: HTMLDivElement | undefined
  const [sidebarOpen, setSidebarOpenRaw] = createSignal(readStoredBool(SIDEBAR_OPEN_KEY, true))
  const [inspectorOpen, setInspectorOpenRaw] = createSignal(readStoredBool(INSPECTOR_OPEN_KEY, true))
  const setSidebarOpen = (next: boolean | ((prev: boolean) => boolean)) => {
    setSidebarOpenRaw((prev) => {
      const value = typeof next === "function" ? next(prev) : next
      writeStoredBool(SIDEBAR_OPEN_KEY, value)
      return value
    })
  }
  const setInspectorOpen = (next: boolean | ((prev: boolean) => boolean)) => {
    setInspectorOpenRaw((prev) => {
      const value = typeof next === "function" ? next(prev) : next
      writeStoredBool(INSPECTOR_OPEN_KEY, value)
      return value
    })
  }
  const [inspectorTab, setInspectorTab] = createSignal<InspectorTab>("usage")
  const [paletteOpen, setPaletteOpen] = createSignal(false)
  const [settingsOpen, setSettingsOpen] = createSignal(false)
  const [settingsTab, setSettingsTab] = createSignal<SettingsTab>("general")
  const [providersOpen, setProvidersOpen] = createSignal(Boolean(props.initialProvidersOpen))
  const [modelPickerOpen, setModelPickerOpen] = createSignal(false)
  const [automationsOpen, setAutomationsOpen] = createSignal(false)
  const [terminalDrawerOpen, setTerminalDrawerOpen] = createSignal(false)
  const [browserPreviewOpen, setBrowserPreviewOpen] = createSignal(false)
  const [threadSearchOpen, setThreadSearchOpen] = createSignal(false)
  const [threadSearchQuery, setThreadSearchQuery] = createSignal("")
  const [threadSearchCursor, setThreadSearchCursor] = createSignal(0)
  const [voiceListening, setVoiceListening] = createSignal(false)
  const [voiceInterim, setVoiceInterim] = createSignal("")
  const [pasteBlobSeq, setPasteBlobSeq] = createSignal(1)
  let threadSearchInput: HTMLInputElement | undefined
  let voiceController: LocalVoiceController | undefined
  const [engineCrons, setEngineCrons] = createSignal<EngineCronRow[]>([])
  const [cronsLoading, setCronsLoading] = createSignal(false)
  const [cronsBusy, setCronsBusy] = createSignal(false)
  const [cronError, setCronError] = createSignal<string | undefined>()
  const [legacyAutomations, setLegacyAutomations] = createSignal<WorkspaceAutomation[]>(
    loadAutomations().filter((item) => item.workspace === (props.workspace ?? "")),
  )
  const [autoNameDraft, setAutoNameDraft] = createSignal("")
  const [autoPromptDraft, setAutoPromptDraft] = createSignal("")
  const [autoKindDraft, setAutoKindDraft] = createSignal<"interval" | "daily" | "weekdays" | "custom">("daily")
  const [autoMinutesDraft, setAutoMinutesDraft] = createSignal(60)
  const [autoTimeDraft, setAutoTimeDraft] = createSignal("09:00")
  const [autoCustomCronDraft, setAutoCustomCronDraft] = createSignal("0 9 * * 1-5")

  const enabledAutomationCount = createMemo(
    () => engineCrons().filter((item) => item.state === "scheduled").length,
  )

  const refreshWorkspaceCrons = async () => {
    setCronsLoading(true)
    try {
      const list = await reader.crons(undefined, props.workspace)
      setEngineCrons(list)
      setCronError(undefined)
    } catch {
      // Older sidecar builds without `all_crons` fall back gracefully to empty list
    } finally {
      setCronsLoading(false)
    }
  }

  createEffect(() => {
    if (!automationsOpen()) return
    void refreshWorkspaceCrons()
  })

  const addAutomation = async (input: { name: string; prompt: string; schedule: AutomationSchedule }) => {
    const name = input.name.trim()
    const prompt = input.prompt.trim()
    if (!name || !prompt || cronsBusy()) return
    const cronExpr = scheduleToCronExpression(input.schedule)
    if (!isValidFiveFieldCron(cronExpr)) {
      setCronError(desktop.t("automations.invalidCron"))
      return
    }
    setCronsBusy(true)
    setCronError(undefined)
    try {
      const sessionID = `ses_${crypto.randomUUID().replaceAll("-", "").slice(0, 24)}`
      await reader.initialize(sessionID, `[Auto] ${name}`)
      await applyRememberedModelIfNeeded(sessionID, undefined)
      await reader.createCron(
        sessionID,
        { prompt, cron: cronExpr, recurring: true, delivery: "queue" },
        name,
      )
      await Promise.all([refreshWorkspaceCrons(), refreshSessions().catch(() => [])])
    } catch (cause) {
      setCronError(cause instanceof Error ? cause.message : String(cause))
    } finally {
      setCronsBusy(false)
    }
  }

  const migrateLegacyAutomations = async () => {
    const items = legacyAutomations()
    if (items.length === 0 || cronsBusy()) return
    setCronsBusy(true)
    setCronError(undefined)
    try {
      for (const task of items) {
        if (!task.enabled) continue
        const sessionID = `ses_${crypto.randomUUID().replaceAll("-", "").slice(0, 24)}`
        await reader.initialize(sessionID, `[Auto] ${task.name}`)
        await applyRememberedModelIfNeeded(sessionID, undefined)
        await reader.createCron(
          sessionID,
          {
            prompt: task.prompt,
            cron: scheduleToCronExpression(task.schedule),
            recurring: true,
            delivery: "queue",
          },
          task.name,
        )
      }
      clearLegacyAutomations()
      setLegacyAutomations([])
      await Promise.all([refreshWorkspaceCrons(), refreshSessions().catch(() => [])])
    } catch (cause) {
      setCronError(cause instanceof Error ? cause.message : String(cause))
    } finally {
      setCronsBusy(false)
    }
  }

  const runCronNow = async (row: EngineCronRow) => {
    if (cronsBusy()) return
    setCronsBusy(true)
    setCronError(undefined)
    try {
      await reader.admit(row.session_id, row.input.prompt, [], { delivery: "queue" })
      if (notifyEnabled()) {
        props.onNotify?.("miao", desktop.t("automations.triggeredNotify", { name: row.name || row.input.prompt.slice(0, 32) }))
      }
      const list = await refreshSessions().catch(() => [] as EngineSessionSummary[])
      const match = list.find((s) => s.id === row.session_id)
      if (match) {
        setAutomationsOpen(false)
        void open(match, { skipWorkspaceSync: true })
      }
    } catch (cause) {
      setCronError(cause instanceof Error ? cause.message : String(cause))
    } finally {
      setCronsBusy(false)
    }
  }

  const cancelWorkspaceCron = async (row: EngineCronRow) => {
    if (cronsBusy()) return
    setCronsBusy(true)
    setCronError(undefined)
    try {
      await reader.cancelCron(row.session_id, row.cron_id)
      await refreshWorkspaceCrons()
    } catch (cause) {
      setCronError(cause instanceof Error ? cause.message : String(cause))
    } finally {
      setCronsBusy(false)
    }
  }

  const rearmWorkspaceCron = async (row: EngineCronRow) => {
    if (cronsBusy()) return
    setCronsBusy(true)
    setCronError(undefined)
    try {
      await reader.createCron(
        row.session_id,
        {
          prompt: row.input.prompt,
          cron: row.cron,
          recurring: row.input.recurring,
          delivery: row.input.delivery,
        },
        row.name,
      )
      await refreshWorkspaceCrons()
    } catch (cause) {
      setCronError(cause instanceof Error ? cause.message : String(cause))
    } finally {
      setCronsBusy(false)
    }
  }

  const openCronSession = async (sessionID: string) => {
    const list = await refreshSessions().catch(() => sessions())
    const match = list.find((s) => s.id === sessionID)
    if (!match) return
    setAutomationsOpen(false)
    void open(match, { skipWorkspaceSync: true })
  }
  const [memoryModalOpen, setMemoryModalOpen] = createSignal(false)
  const [memoryDocKind, setMemoryDocKind] = createSignal<WorkspaceDocKind>("memory")
  const [memoryDocExists, setMemoryDocExists] = createSignal(false)
  const [memoryDocPath, setMemoryDocPath] = createSignal("")
  const [memoryDocDraft, setMemoryDocDraft] = createSignal("")
  const [memoryDocLoading, setMemoryDocLoading] = createSignal(false)
  const [memoryDocSaving, setMemoryDocSaving] = createSignal(false)
  const [memoryDocNotice, setMemoryDocNotice] = createSignal<string | undefined>()
  const [memoryDocError, setMemoryDocError] = createSignal<string | undefined>()

  const loadMemoryDoc = async (kind: WorkspaceDocKind) => {
    setMemoryDocKind(kind)
    setMemoryDocNotice(undefined)
    setMemoryDocError(undefined)
    const ws = props.workspace?.trim()
    if (!props.onReadWorkspaceDoc || !ws) {
      setMemoryDocExists(false)
      setMemoryDocPath(workspaceDocRelativePath(kind))
      setMemoryDocDraft("")
      return
    }
    setMemoryDocLoading(true)
    try {
      const doc = await props.onReadWorkspaceDoc(ws, kind)
      setMemoryDocExists(doc.exists)
      setMemoryDocPath(doc.path)
      setMemoryDocDraft(doc.content)
    } catch (cause) {
      setMemoryDocError(cause instanceof Error ? cause.message : String(cause))
    } finally {
      setMemoryDocLoading(false)
    }
  }

  const openMemoryModal = (kind: WorkspaceDocKind = "memory") => {
    setMemoryModalOpen(true)
    void loadMemoryDoc(kind)
  }

  const saveMemoryDoc = async () => {
    const ws = props.workspace?.trim()
    if (!props.onWriteWorkspaceDoc || !ws) return
    setMemoryDocSaving(true)
    setMemoryDocNotice(undefined)
    setMemoryDocError(undefined)
    try {
      const saved = await props.onWriteWorkspaceDoc(ws, memoryDocKind(), memoryDocDraft())
      setMemoryDocExists(saved.exists)
      setMemoryDocPath(saved.path)
      setMemoryDocNotice(desktop.t("memory.saved"))
      window.setTimeout(() => setMemoryDocNotice(undefined), 2400)
    } catch (cause) {
      setMemoryDocError(cause instanceof Error ? cause.message : String(cause))
    } finally {
      setMemoryDocSaving(false)
    }
  }

  const generateMemoryWithAi = () => {
    const prompt = buildGenerateWorkspaceDocPrompt(memoryDocKind(), desktop.isZh())
    setMemoryModalOpen(false)
    void submit(prompt)
  }
  const [workspaceMenuOpen, setWorkspaceMenuOpen] = createSignal(false)
  const [lightbox, setLightbox] = createSignal<AttachmentPreview>()
  const [dragOver, setDragOver] = createSignal(false)
  const [recentWorkspaces, setRecentWorkspaces] = createSignal<string[]>(rememberWorkspace(props.workspace))
  let workspaceMenuRef: HTMLDivElement | undefined

  createEffect(() => {
    if (!ecosystemMenuOpen()) return
    const handlePointerDown = (event: MouseEvent) => {
      if (ecosystemMenuRef && !ecosystemMenuRef.contains(event.target as Node)) {
        setEcosystemMenuOpen(false)
      }
    }
    const handleKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") setEcosystemMenuOpen(false)
    }
    window.addEventListener("mousedown", handlePointerDown)
    window.addEventListener("keydown", handleKeyDown)
    onCleanup(() => {
      window.removeEventListener("mousedown", handlePointerDown)
      window.removeEventListener("keydown", handleKeyDown)
    })
  })

  createEffect(() => {
    if (!workspaceMenuOpen()) return
    const handlePointerDown = (event: MouseEvent) => {
      if (workspaceMenuRef && !workspaceMenuRef.contains(event.target as Node)) {
        setWorkspaceMenuOpen(false)
      }
    }
    const handleKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") setWorkspaceMenuOpen(false)
    }
    window.addEventListener("mousedown", handlePointerDown)
    window.addEventListener("keydown", handleKeyDown)
    onCleanup(() => {
      window.removeEventListener("mousedown", handlePointerDown)
      window.removeEventListener("keydown", handleKeyDown)
    })
  })

  // Inspector data backed directly by Rust engine RPCs
  const [sessionStateDoc, setSessionStateDoc] = createSignal<EngineSessionStateDocument>()
  const [vcsStatus, setVcsStatus] = createSignal<EngineVcsStatus>()
  const [vcsLoading, setVcsLoading] = createSignal(false)
  const [selectedDiffPath, setSelectedDiffPath] = createSignal<string>()
  const [selectedDiff, setSelectedDiff] = createSignal<EngineVcsDiff>()
  const [diffLoading, setDiffLoading] = createSignal(false)
  const [jobsData, setJobsData] = createSignal<{ jobs?: Array<Record<string, unknown>>; subagents?: Array<Record<string, unknown>> }>()
  const [childSessions, setChildSessions] = createSignal<EngineChildSession[]>([])
  const [parentReturnSession, setParentReturnSession] = createSignal<EngineSessionSummary | undefined>()
  const [usageData, setUsageData] = createSignal<Record<string, unknown>>()
  const [hourlyUsage, setHourlyUsage] = createSignal<EngineHourlyUsage>()
  const [planQuota, setPlanQuota] = createSignal<EnginePlanQuota>()
  const [forking, setForking] = createSignal(false)
  const [proofModalOpen, setProofModalOpen] = createSignal(false)
  const [raceModalOpen, setRaceModalOpen] = createSignal(false)
  const [activeRace, setActiveRace] = createSignal<EngineRaceInfo | undefined>()
  const [handoffModalOpen, setHandoffModalOpen] = createSignal(false)
  const [groupState, setGroupStateRaw] = createSignal<SessionGroupState>(loadSessionGroupState())
  const [draftGroupId, setDraftGroupId] = createSignal<string | undefined>()
  const [groupDialog, setGroupDialog] = createSignal<
    | { kind: "create"; name: string; color: SessionGroupColor; assignSessionId?: string }
    | { kind: "edit"; group: SessionGroup; name: string; color: SessionGroupColor }
  >()
  const [draggingSessionId, setDraggingSessionId] = createSignal<string>()
  const [dropTargetKey, setDropTargetKey] = createSignal<string>()
  const [worktrees, setWorktrees] = createSignal<EngineWorktree[]>([])
  const [worktreeDraft, setWorktreeDraft] = createSignal("")
  const [worktreeBusy, setWorktreeBusy] = createSignal(false)
  const [worktreeError, setWorktreeError] = createSignal<string>()
  const [revertTarget, setRevertTarget] = createSignal<{ seq: number; prompt: string } | undefined>()
  const [revertPreviewData, setRevertPreviewData] = createSignal<EngineRevertPreview | undefined>()
  const [revertLoading, setRevertLoading] = createSignal(false)
  const [revertBusy, setRevertBusy] = createSignal(false)
  const [revertError, setRevertError] = createSignal<string>()
  const [unreverting, setUnreverting] = createSignal(false)
  const [previewPath, setPreviewPath] = createSignal<string | undefined>()
  const [previewDoc, setPreviewDoc] = createSignal<DocumentPreview | undefined>()
  const [previewLoading, setPreviewLoading] = createSignal(false)
  const [previewError, setPreviewError] = createSignal<string | undefined>()

  const handlePreviewPath = async (fullPath: string) => {
    setPreviewPath(fullPath)
    setPreviewDoc(undefined)
    setPreviewError(undefined)
    if (!props.onReadFileBase64) {
      props.onOpenPath(fullPath)
      setPreviewPath(undefined)
      return
    }
    setPreviewLoading(true)
    try {
      const base64 = await props.onReadFileBase64(fullPath)
      const doc = await parseDocumentPreviewFromBase64(fullPath, base64)
      setPreviewDoc(doc)
    } catch (cause) {
      setPreviewError(cause instanceof Error ? cause.message : String(cause))
    } finally {
      setPreviewLoading(false)
    }
  }
  const [selectedVariant, setSelectedVariant] = createSignal<string | undefined>(loadRememberedEffort())
  const [effortMenuOpen, setEffortMenuOpen] = createSignal(false)
  const [handoffMenuOpen, setHandoffMenuOpen] = createSignal(false)
  const [handoffTargetMode, setHandoffTargetMode] = createSignal<"build" | "plan">("build")
  const [deliveryMode, setDeliveryMode] = createSignal<"steer" | "queue">("steer")
  const [pendingQueue, setPendingQueue] = createSignal<EnginePendingInput[]>([])
  const [editingInput, setEditingInput] = createSignal<{ id: string; text: string } | undefined>()
  const [queueBusy, setQueueBusy] = createSignal(false)
  const [finishedSessions, setFinishedSessions] = createSignal<Set<string>>(new Set())
  const prevActiveRuns = new Map<string, boolean>()

  const refreshPendingInputs = async (sessionID = selected()) => {
    if (!sessionID) {
      setPendingQueue([])
      return
    }
    try {
      const list = await reader.pendingInputs(sessionID)
      if (selected() === sessionID) setPendingQueue(list)
    } catch {
      if (selected() === sessionID) setPendingQueue([])
    }
  }

  const saveEditedInput = async () => {
    const sessionID = selected()
    const editing = editingInput()
    if (!sessionID || !editing || queueBusy()) return
    const nextPrompt = editing.text.trim()
    if (!nextPrompt) return
    setQueueBusy(true)
    try {
      await reader.editInput(sessionID, editing.id, nextPrompt)
      setEditingInput(undefined)
      await refreshPendingInputs(sessionID)
    } catch (cause) {
      fail(cause)
    } finally {
      setQueueBusy(false)
    }
  }

  const cancelPendingInput = async (inputID: string) => {
    const sessionID = selected()
    if (!sessionID || queueBusy()) return
    setQueueBusy(true)
    try {
      await reader.cancelInput(sessionID, inputID)
      if (editingInput()?.id === inputID) setEditingInput(undefined)
      await refreshPendingInputs(sessionID)
    } catch (cause) {
      fail(cause)
    } finally {
      setQueueBusy(false)
    }
  }

  const handleCancelJob = async (jobID: string) => {
    const sessionID = selected()
    if (!sessionID) return
    try {
      await reader.cancelJob(sessionID, jobID)
      await reader.jobs(sessionID).then(setJobsData).catch(() => {})
    } catch (cause) {
      fail(cause)
    }
  }

  const handleStopAllJobs = async () => {
    const sessionID = selected()
    if (!sessionID) return
    try {
      await reader.stopAllJobs(sessionID)
      await reader.jobs(sessionID).then(setJobsData).catch(() => {})
    } catch (cause) {
      fail(cause)
    }
  }

  const handleOpenChildSession = async (childSessionId: string) => {
    const currentId = selected()
    const currentSession = sessions().find((s) => s.id === currentId)
    if (currentSession) setParentReturnSession(currentSession)
    const existing = sessions().find((s) => s.id === childSessionId)
    if (existing) {
      await open(existing, { skipWorkspaceSync: true })
      return
    }
    const child = childSessions().find((c) => c.session_id === childSessionId)
    await open(
      {
        id: childSessionId,
        title: child?.title || child?.agent || childSessionId,
        location: props.workspace,
        updatedAt: child?.updated_at_ms ?? Date.now(),
        pinned: false,
        archived: false,
      },
      { skipWorkspaceSync: true },
    )
  }

  const handleFollowUpChild = async (childSessionId: string, prompt: string) => {
    const parentId = selected()
    const trimmed = prompt.trim()
    if (!trimmed) return
    try {
      await reader.admit(childSessionId, trimmed)
      if (parentId) {
        await Promise.all([
          reader.children(parentId).then(setChildSessions).catch(() => {}),
          reader.jobs(parentId).then(setJobsData).catch(() => {}),
        ])
      }
    } catch (cause) {
      fail(cause)
    }
  }

  const handleCancelChild = async (childSessionId: string) => {
    const parentId = selected()
    try {
      await reader.cancel(childSessionId)
      if (parentId) {
        await Promise.all([
          reader.children(parentId).then(setChildSessions).catch(() => {}),
          reader.jobs(parentId).then(setJobsData).catch(() => {}),
        ])
      }
    } catch (cause) {
      fail(cause)
    }
  }

  const openRevertDialog = async (seq: number, prompt: string) => {
    const sessionID = selected()
    if (!sessionID || view().running) return
    setRevertTarget({ seq, prompt })
    setRevertPreviewData(undefined)
    setRevertError(undefined)
    setRevertLoading(true)
    try {
      const preview = await reader.revertPreview(sessionID, seq)
      setRevertPreviewData(preview)
    } catch (cause) {
      setRevertError(cause instanceof Error ? cause.message : String(cause))
    } finally {
      setRevertLoading(false)
    }
  }

  const confirmCheckpointRevert = async (options: { files: boolean; history: boolean; force: boolean }) => {
    const sessionID = selected()
    const target = revertTarget()
    if (!sessionID || !target || revertBusy()) return
    setRevertBusy(true)
    setRevertError(undefined)
    try {
      await reader.revertStage(sessionID, {
        boundarySeq: target.seq,
        files: options.files,
        history: options.history,
        force: options.force,
      })
      await reader.revertCommit(sessionID)
      setRevertTarget(undefined)
      const [freshState, freshEvents] = await Promise.all([
        reader.snapshot(sessionID).catch(() => undefined),
        reader.events(sessionID, 0).catch(() => undefined),
      ])
      if (freshState) setState(freshState)
      if (freshEvents) {
        setEvents(freshEvents)
        rememberSessionEvents(sessionID, freshEvents)
      }
      void refreshVcs(sessionID)
      void refreshSessions().catch(() => {})
    } catch (cause) {
      setRevertError(cause instanceof Error ? cause.message : String(cause))
    } finally {
      setRevertBusy(false)
    }
  }

  const handleUnrevert = async () => {
    const sessionID = selected()
    if (!sessionID || unreverting() || view().running) return
    setUnreverting(true)
    try {
      await reader.unrevert(sessionID)
      const [freshState, freshEvents] = await Promise.all([
        reader.snapshot(sessionID).catch(() => undefined),
        reader.events(sessionID, 0).catch(() => undefined),
      ])
      if (freshState) setState(freshState)
      if (freshEvents) {
        setEvents(freshEvents)
        rememberSessionEvents(sessionID, freshEvents)
      }
      void refreshVcs(sessionID)
      void refreshSessions().catch(() => {})
    } catch (cause) {
      fail(cause)
    } finally {
      setUnreverting(false)
    }
  }

  const refreshWorktrees = async () => {
    const root = vcsStatus()?.root ?? props.workspace
    if (!root) {
      setWorktrees([])
      return
    }
    try {
      const list = await reader.worktrees(root)
      setWorktrees(Array.isArray(list) ? list : [])
      setWorktreeError(undefined)
    } catch {
      setWorktrees([])
    }
  }

  const createAndSwitchWorktree = async () => {
    const root = vcsStatus()?.root ?? props.workspace
    const name = normalizeWorktreeName(worktreeDraft())
    if (!root || !name || worktreeBusy()) return
    setWorktreeBusy(true)
    setWorktreeError(undefined)
    try {
      const created = await reader.worktreeCreate(root, name)
      setWorktreeDraft("")
      setWorkspaceMenuOpen(false)
      await refreshWorktrees()
      props.onSelectWorkspace(created.path, selected())
    } catch (cause) {
      setWorktreeError(cause instanceof Error ? cause.message : String(cause))
    } finally {
      setWorktreeBusy(false)
    }
  }

  const removeWorktreeByName = async (name: string) => {
    const root = vcsStatus()?.root ?? props.workspace
    if (!root || worktreeBusy()) return
    setWorktreeBusy(true)
    setWorktreeError(undefined)
    try {
      await reader.worktreeRemove(root, name, false)
      await refreshWorktrees()
    } catch (cause) {
      setWorktreeError(cause instanceof Error ? cause.message : String(cause))
    } finally {
      setWorktreeBusy(false)
    }
  }

  const updateGroupState = (updater: (prev: SessionGroupState) => SessionGroupState) => {
    setGroupStateRaw((prev) => {
      const next = updater(prev)
      saveSessionGroupState(next)
      return next
    })
  }

  const setGroupMode = (nextMode: SidebarGroupMode) => {
    updateGroupState((prev) => ({ ...prev, mode: nextMode }))
  }

  const confirmGroupDialog = () => {
    const current = groupDialog()
    if (!current) return
    const trimmed = current.name.trim()
    if (!trimmed) return
    setGroupDialog(undefined)
    if (current.kind === "create") {
      updateGroupState((prev) => {
        const created = createSessionGroup(prev, trimmed, current.color)
        if (!created) return prev
        if (current.assignSessionId) {
          return assignSessionToGroup(created.state, current.assignSessionId, created.group.id)
        }
        return created.state
      })
      return
    }
    updateGroupState((prev) => renameSessionGroup(prev, current.group.id, trimmed, current.color))
  }

  const displayTitle = (title: string | undefined, preview?: string) =>
    resolveSessionDisplayTitle(title, preview, desktop.isZh() ? "新的任务" : "New Task")

  const visibleSessions = createMemo(() => {
    const liveTimes = liveUpdatedAt()
    return sessions()
      .filter((row) => !isEmptyDraftSession(row, selected()))
      .map((row) => {
        const liveTime = liveTimes[row.id] ?? 0
        return liveTime > row.updatedAt ? { ...row, updatedAt: liveTime } : row
      })
      .sort((a, b) => b.updatedAt - a.updatedAt)
  })
  const touchSessionTimestamp = (sessionId: string, at = Date.now()) => {
    setLiveUpdatedAt((prev) => ((prev[sessionId] ?? 0) >= at ? prev : { ...prev, [sessionId]: at }))
  }
  const draftGroup = createMemo(() => {
    const id = draftGroupId()
    return id ? groupState().groups.find((g) => g.id === id) : undefined
  })

  const welcomeIme = createImeGuard()
  const composerIme = createImeGuard()
  const resetImeGuards = () => {
    welcomeIme.reset()
    composerIme.reset()
  }
  onMount(() => {
    const onWindowBlur = () => resetImeGuards()
    const onVisibility = () => {
      if (document.hidden) resetImeGuards()
    }
    window.addEventListener("blur", onWindowBlur)
    document.addEventListener("visibilitychange", onVisibility)
    onCleanup(() => {
      window.removeEventListener("blur", onWindowBlur)
      document.removeEventListener("visibilitychange", onVisibility)
    })
  })
  const insertNewlineAtCursor = (el: HTMLTextAreaElement) => {
    const value = el.value
    const start = el.selectionStart ?? value.length
    const end = el.selectionEnd ?? value.length
    const next = `${value.slice(0, start)}\n${value.slice(end)}`
    setDraft(next)
    queueMicrotask(() => {
      el.selectionStart = start + 1
      el.selectionEnd = start + 1
    })
  }
  let scroller: HTMLDivElement | undefined
  let pinnedToBottom = true
  let programmaticScroll = false
  let transcriptResizeObserver: ResizeObserver | undefined
  let composer: HTMLTextAreaElement | undefined
  let fileInput: HTMLInputElement | undefined

  const applyScrollBottom = () => {
    const element = scroller
    if (!element || !pinnedToBottom) return
    programmaticScroll = true
    element.scrollTop = element.scrollHeight
    requestAnimationFrame(() => {
      programmaticScroll = false
    })
  }

  const scrollToBottom = (force = false) => {
    if (force) pinnedToBottom = true
    if (!pinnedToBottom) return
    queueMicrotask(() => {
      applyScrollBottom()
      requestAnimationFrame(applyScrollBottom)
    })
  }

  const view = createMemo(() => deriveSessionView(events()))
  const threadSearchMatches = createMemo(() =>
    threadSearchOpen() ? findTimelineMatches(view().timeline, threadSearchQuery()) : [],
  )
  const activeSearchMatch = createMemo(() => {
    const list = threadSearchMatches()
    if (list.length === 0) return undefined
    const idx = ((threadSearchCursor() % list.length) + list.length) % list.length
    return list[idx]
  })
  const activeSearchTimelineIdx = createMemo(() => activeSearchMatch()?.timelineIndex)

  const scrollToTimelineIndex = (timelineIdx: number | undefined) => {
    if (timelineIdx === undefined) return
    queueMicrotask(() => {
      const target = document.querySelector<HTMLElement>(`[data-timeline-idx="${timelineIdx}"]`)
      target?.scrollIntoView({ behavior: "smooth", block: "center" })
    })
  }

  const stepThreadSearch = (delta: number) => {
    const list = threadSearchMatches()
    if (list.length === 0) return
    const next = ((threadSearchCursor() + delta) % list.length + list.length) % list.length
    setThreadSearchCursor(next)
    scrollToTimelineIndex(list[next]?.timelineIndex)
  }

  const handleLargeTextPaste = async (text: string) => {
    const seq = pasteBlobSeq()
    setPasteBlobSeq((n) => n + 1)
    const spec = buildLargePasteSpec(text, seq)
    try {
      const prepared = await prepareAttachment({
        name: spec.name,
        mime: spec.mime,
        size: spec.size,
        data: spec.dataBase64,
      })
      addAttachments([{ ...prepared, inlineText: spec.inlineText }])
    } catch {
      // Fallback: if persistence is unavailable (e.g. plain browser dev mode), keep inline.
      setDraft((prev) => (prev ? `${prev}\n${text}` : text))
    }
  }

  const inlineAttachmentText = (index: number) => {
    const item = attached()[index]
    if (!item?.inlineText) return
    const restored = item.inlineText
    setAttached((prev) => prev.filter((_, i) => i !== index))
    setDraft((prev) => (prev ? `${prev}\n${restored}` : restored))
    composer?.focus()
  }

  const toggleVoiceInput = () => {
    if (voiceListening()) {
      voiceController?.stop()
      return
    }
    voiceController?.stop()
    voiceController = createLocalVoiceController({
      lang: desktop.isZh() ? "zh-CN" : "en-US",
      onInterim: (text) => setVoiceInterim(text),
      onFinal: (text) => {
        setDraft((prev) => (prev.trim() ? `${prev.trimEnd()} ${text}` : text))
      },
      onStateChange: (listening) => setVoiceListening(listening),
      onError: (msg) => fail(msg),
    })
    voiceController.start()
  }

  onCleanup(() => {
    voiceController?.stop()
  })
  const needsYouItems = createMemo(() =>
    collectNeedsYouItems({
      sessions: visibleSessions(),
      selectedId: selected(),
      selectedStatus: view().status,
      finishedIds: finishedSessions(),
      fallbackTitle: desktop.t("sidebar.newTask"),
    }),
  )
  const fail = (cause: unknown) => {
    if (cause instanceof AttachmentError) {
      if (cause.code === "too_many") {
        setError(desktop.t("composer.attachTooMany", { count: MAX_ATTACHMENTS }))
        return
      }
      if (cause.code === "inline_budget") {
        setError(desktop.t("composer.attachInlineBudget", { limit: TOTAL_INLINE_BASE64_BYTES / (1024 * 1024) }))
        return
      }
      if (cause.code === "image_too_large") {
        setError(desktop.t("composer.attachImageTooLarge", { limit: IMAGE_MAX_BASE64_BYTES / (1024 * 1024) }))
        return
      }
      if (cause.code === "image_input_too_large") {
        setError(desktop.t("composer.attachImageInputTooLarge", { limit: IMAGE_INPUT_MAX_BYTES / (1024 * 1024) }))
        return
      }
      if (cause.code === "image_unreadable") {
        setError(desktop.t("composer.attachImageUnreadable"))
        return
      }
      if (cause.code === "attachment_too_large") {
        setError(desktop.t("composer.attachTooLarge", { limit: MAX_LOCAL_ATTACHMENT_BYTES / (1024 * 1024) }))
        return
      }
      if (cause.code === "unsupported") {
        setError(desktop.t("composer.attachUnsupported"))
        return
      }
      if (cause.code === "read_failed") {
        setError(desktop.t("composer.attachReadFailed", { name: cause.detail ?? "" }))
        return
      }
    }
    setError(cause instanceof Error ? cause.message : String(cause))
  }

  type SidebarSection = {
    key: string
    label: string
    rows: EngineSessionSummary[]
    collapsed: boolean
    customGroup?: SessionGroup
    folderPath?: string
    showWhenEmpty?: boolean
  }

  const groups = createMemo<SidebarSection[]>(() => {
    const needle = query().trim().toLowerCase()
    const filter = sidebarFilter()
    const gState = groupState()
    const searching = needle.length > 0
    const rows = visibleSessions().filter((row) => {
      const label = displayTitle(row.title, row.preview).toLowerCase()
      const folder = basenameOf(row.location).toLowerCase()
      const assignedGroup = gState.assignments[row.id]
      const groupName = assignedGroup
        ? (gState.groups.find((g) => g.id === assignedGroup)?.name.toLowerCase() ?? "")
        : ""
      const matches = !needle || label.includes(needle) || folder.includes(needle) || groupName.includes(needle)
      if (filter === "archived") return row.archived && matches
      if (row.archived) return false
      if (filter === "pinned" && !row.pinned) return false
      return matches
    })
    if (filter === "archived") {
      return [
        {
          key: "archived",
          label: desktop.t("sidebar.archived"),
          rows,
          collapsed: false,
        },
      ]
    }
    if (gState.mode === "folder") {
      const nativeRows = rows.filter((row) => !isExternalSyncedSession(row.id))
      const externalRows = rows.filter((row) => isExternalSyncedSession(row.id))
      const byFolder = new Map<string, { label: string; folderPath?: string; rows: EngineSessionSummary[] }>()
      for (const row of nativeRows) {
        const key = normalizeWorkspacePath(row.location) || "__default__"
        const existing = byFolder.get(key)
        if (existing) {
          existing.rows.push(row)
        } else {
          byFolder.set(key, {
            label: basenameOf(row.location) || desktop.t("workspace.default"),
            folderPath: row.location,
            rows: [row],
          })
        }
      }
      const folderSections: SidebarSection[] = Array.from(byFolder.entries()).map(([key, bucket]) => ({
        key: `folder:${key}`,
        label: bucket.label,
        folderPath: bucket.folderPath,
        rows: bucket.rows,
        collapsed: !searching && Boolean(gState.collapsedSections[`folder:${key}`]),
      }))
      if (externalRows.length > 0) {
        folderSections.push({
          key: "external",
          label: desktop.t("sidebar.externalSynced"),
          rows: externalRows,
          collapsed: !searching && (gState.collapsedSections.external ?? true),
        })
      }
      return folderSections
    }

    const sections: SidebarSection[] = []
    const pinned = rows.filter((row) => row.pinned)
    if (pinned.length > 0) {
      sections.push({
        key: "pinned",
        label: language.t("desktop.surface.group.pinned"),
        rows: pinned,
        collapsed: !searching && Boolean(gState.collapsedSections.pinned),
      })
    }
    const unpinned = rows.filter((row) => !row.pinned)
    const assignedSet = new Set<string>()
    for (const custom of gState.groups) {
      const memberRows = unpinned.filter((row) => gState.assignments[row.id] === custom.id)
      for (const row of memberRows) assignedSet.add(row.id)
      sections.push({
        key: `group:${custom.id}`,
        label: custom.name,
        rows: memberRows,
        collapsed: !searching && Boolean(custom.collapsed),
        customGroup: custom,
        showWhenEmpty: !searching && filter === "all",
      })
    }
    const ungrouped = unpinned.filter((row) => !assignedSet.has(row.id))
    const nativeUngrouped = ungrouped.filter((row) => !isExternalSyncedSession(row.id))
    const externalRows = ungrouped.filter((row) => isExternalSyncedSession(row.id))
    const todayRows = nativeUngrouped.filter((row) => isSessionToday(row.updatedAt))
    const earlierRows = nativeUngrouped.filter((row) => !isSessionToday(row.updatedAt))
    if (todayRows.length > 0) {
      sections.push({
        key: "today",
        label: language.t("desktop.surface.group.today"),
        rows: todayRows,
        collapsed: !searching && Boolean(gState.collapsedSections.today),
      })
    }
    if (earlierRows.length > 0) {
      sections.push({
        key: "earlier",
        label: language.t("desktop.surface.group.earlier"),
        rows: earlierRows,
        collapsed: !searching && Boolean(gState.collapsedSections.earlier),
      })
    }
    if (externalRows.length > 0) {
      sections.push({
        key: "external",
        label: desktop.t("sidebar.externalSynced"),
        rows: externalRows,
        collapsed: !searching && (gState.collapsedSections.external ?? true),
      })
    }
    return sections
  })

  const slashSuggestions = createMemo(() => {
    const text = draft()
    if (!text.startsWith("/") || text.includes(" ") || text.includes("\n")) return []
    const lower = text.toLowerCase()
    return SLASH_COMMANDS.filter((cmd) => cmd.name.startsWith(lower))
  })

  const changedFilePaths = createMemo(() => (vcsStatus()?.files ?? []).map((file) => file.path))
  const artifactFilePaths = createMemo(() => view().artifacts.map((item) => item.path))

  const activeMentionTrigger = createMemo(() => {
    const trigger = extractActiveMentionQuery(draft(), cursorPos())
    if (!trigger) return undefined
    const key = `${trigger.start}:${trigger.query}`
    if (mentionDismissed() === key) return undefined
    return trigger
  })

  const mentionSuggestions = createMemo(() => {
    const trigger = activeMentionTrigger()
    if (!trigger) return []
    const selectedIds = new Set(mentions().map((item) => item.id))
    const currentId = selected()
    const sessionCandidates = visibleSessions()
      .filter((s) => s.id !== currentId && !s.archived)
      .slice(0, 40)
      .map((s) => ({
        id: s.id,
        title: displayTitle(s.title, s.preview),
        detail: isExternalSyncedSession(s.id)
          ? desktop.t("composer.mentionSessionExternal")
          : desktop.t("composer.mentionSession"),
        isExternal: isExternalSyncedSession(s.id),
      }))
    return rankMentionCandidates(
      trigger.query,
      {
        changedFiles: changedFilePaths(),
        artifactFiles: artifactFilePaths(),
        workspaceFiles: workspaceFiles(),
        sessions: sessionCandidates,
        selectedIds,
      },
      10,
    )
  })

  const goalState = createMemo(() =>
    deriveSessionGoalState({
      sessionState: sessionStateDoc(),
      events: events(),
      todos: extractSessionTodos(sessionStateDoc()),
      recoveries: recoveries(),
      isRunning: view().running,
    }),
  )

  const activeRecoveryKey = createMemo(() => {
    const sid = selected()
    const g = goalState()
    if (!sid || !g.needsResume) return undefined
    const recIds = g.unresolvedRecoveries.map((r) => r.call_id).join(",")
    return `${sid}:${g.interruptedSeq ?? 0}:${recIds}`
  })

  const refreshRecoveries = async (sessionID = selected()) => {
    if (!sessionID) {
      setRecoveries([])
      return
    }
    const list = await reader.recoveries(sessionID).catch(() => [])
    if (selected() === sessionID) setRecoveries(list)
  }

  const handleResumeInterrupted = async () => {
    const sessionID = selected()
    if (!sessionID) return
    const g = goalState()
    if (g.unresolvedRecoveries.length > 0) {
      const first = g.unresolvedRecoveries[0]
      setBusy(true)
      try {
        await reader.resolveRecovery(sessionID, first.call_id, "retry", true)
        await refreshRecoveries(sessionID)
      } catch (cause) {
        fail(cause)
      } finally {
        setBusy(false)
      }
      return
    }
    const key = activeRecoveryKey()
    if (key) setDismissedRecoveryKey(key)
    await submit(buildGoalResumePrompt(g, desktop.isZh()))
  }

  createEffect(() => {
    if (!autoResume()) return
    const key = activeRecoveryKey()
    if (!key || autoResumedKeys.has(key) || busy() || loadingSession()) return
    autoResumedKeys.add(key)
    void handleResumeInterrupted()
  })

  createEffect(() => {
    const list = mentionSuggestions()
    if (mentionIndex() >= list.length) setMentionIndex(0)
  })

  const loadWorkspaceFilesOnce = async (sessionID = selected()) => {
    if (!sessionID || workspaceFilesLoaded()) return
    setWorkspaceFilesLoaded(true)
    try {
      const res = (await reader.shell(sessionID, "git ls-files --cached --others --exclude-standard", 6_000)) as {
        call_id?: string
        state?: string
        stdout?: string
        result?: { output?: string }
      }
      let output = res?.result?.output ?? res?.stdout ?? ""
      if (!output && res?.call_id && (res.state === "pending" || res.state === "running")) {
        for (let attempt = 0; attempt < 25; attempt += 1) {
          await new Promise((resolve) => setTimeout(resolve, 120))
          const status = await reader.shellStatus(sessionID, res.call_id)
          if (status?.state !== "pending" && status?.state !== "running") {
            output = status?.result?.output ?? ""
            break
          }
        }
      }
      if (output) setWorkspaceFiles(parseWorkspaceFileList(output))
    } catch {
      setWorkspaceFilesLoaded(false)
    }
  }

  createEffect(() => {
    if (activeMentionTrigger() && !workspaceFilesLoaded()) {
      void loadWorkspaceFilesOnce()
    }
  })

  const pickMention = (item: ContextMention, el?: HTMLTextAreaElement) => {
    setMentions((prev) => (prev.some((existing) => existing.id === item.id) ? prev : [...prev, item]))
    const trigger = activeMentionTrigger()
    if (trigger) {
      const updated = removeMentionTrigger(draft(), trigger)
      setDraft(updated.text)
      setCursorPos(updated.cursor)
      queueMicrotask(() => {
        const target = el ?? composer
        if (!target) return
        target.focus()
        target.selectionStart = updated.cursor
        target.selectionEnd = updated.cursor
      })
    }
    setMentionIndex(0)
    setMentionDismissed(undefined)
  }

  const triggerMentionInsert = () => {
    const target = composer
    const current = draft()
    const pos = target?.selectionStart ?? current.length
    const needsSpace = pos > 0 && !/\s/.test(current[pos - 1])
    const insertion = needsSpace ? " @" : "@"
    const next = `${current.slice(0, pos)}${insertion}${current.slice(pos)}`
    const nextCursor = pos + insertion.length
    setMentionDismissed(undefined)
    setDraft(next)
    setCursorPos(nextCursor)
    if (!workspaceFilesLoaded()) void loadWorkspaceFilesOnce()
    queueMicrotask(() => {
      if (!target) return
      target.focus()
      target.selectionStart = nextCursor
      target.selectionEnd = nextCursor
    })
  }

  const handleMentionKeyDown = (event: KeyboardEvent, el: HTMLTextAreaElement): boolean => {
    const list = mentionSuggestions()
    if (list.length === 0) return false
    if (event.key === "ArrowDown") {
      event.preventDefault()
      setMentionIndex((idx) => (idx + 1) % list.length)
      return true
    }
    if (event.key === "ArrowUp") {
      event.preventDefault()
      setMentionIndex((idx) => (idx - 1 + list.length) % list.length)
      return true
    }
    if ((event.key === "Enter" && !event.shiftKey && !event.altKey) || event.key === "Tab") {
      event.preventDefault()
      const chosen = list[mentionIndex()] ?? list[0]
      if (chosen) pickMention(chosen, el)
      return true
    }
    if (event.key === "Escape") {
      event.preventDefault()
      const trigger = activeMentionTrigger()
      if (trigger) setMentionDismissed(`${trigger.start}:${trigger.query}`)
      return true
    }
    return false
  }

  // Auto-scroll to latest message when pinned (e.g. switching sessions/pages or submitting) or near bottom
  createEffect(() => {
    selected()
    loadingSession()
    events()
    streamingText()
    streamingThinking()
    const element = scroller
    if (element && shouldFollowBottom(pinnedToBottom, element)) {
      scrollToBottom(true)
    }
  })

  // Notify user when window is unfocused/hidden and an approval, question, or run completion arrives
  let lastStatus: string | undefined
  createEffect(() => {
    const currentStatus = view().status
    const windowAway = document.hidden || !document.hasFocus()
    if (notifyEnabled() && lastStatus && lastStatus !== currentStatus && windowAway) {
      if (currentStatus === "approval") props.onNotify?.("miao", desktop.t("approval.title"))
      else if (currentStatus === "question") props.onNotify?.("miao", desktop.t("question.title"))
      else if (lastStatus === "running" && currentStatus === "idle") {
        props.onNotify?.("miao", state()?.title ?? desktop.t("status.idle"))
      }
    }
    lastStatus = currentStatus
  })

  // Keep desktop window title synchronized with unread finished & attention counts
  createEffect(() => {
    const needsAttention = view().status === "approval" || view().status === "question" ? 1 : 0
    const unreadFinished = finishedSessions().size
    document.title = formatWindowTitle(unreadFinished + needsAttention, "miao")
  })

  const resolveWorkspaceSessionId = () =>
    selected() ?? sessions().find((item) => !item.archived)?.id ?? sessions()[0]?.id

  const refreshVcs = async (sessionID = resolveWorkspaceSessionId()) => {
    if (!sessionID) return
    setVcsLoading(true)
    try {
      const status = await reader.vcsStatus(sessionID)
      setVcsStatus(status)
      const currentPath = selectedDiffPath()
      const fileList = status.files ?? []
      if (currentPath && fileList.some((file) => file.path === currentPath)) {
        await loadDiff(sessionID, currentPath)
      } else if (fileList[0]) {
        setSelectedDiffPath(fileList[0].path)
        await loadDiff(sessionID, fileList[0].path)
      } else {
        setSelectedDiffPath(undefined)
        setSelectedDiff(undefined)
      }
    } catch {
      setVcsStatus(undefined)
    } finally {
      setVcsLoading(false)
    }
  }

  const loadDiff = async (sessionID: string, path: string) => {
    setDiffLoading(true)
    try {
      setSelectedDiff(await reader.vcsDiff(sessionID, path))
    } catch {
      setSelectedDiff(undefined)
    } finally {
      setDiffLoading(false)
    }
  }

  const refreshMiaoWallet = async (forcePick = false) => {
    if (miaoWalletBusy()) return
    setMiaoWalletBusy(true)
    try {
      let pendingForcePick = forcePick
      try {
        if (sessionStorage.getItem("miao.desktop.autoPickWalletModel") === "1") {
          sessionStorage.removeItem("miao.desktop.autoPickWalletModel")
          pendingForcePick = true
        }
      } catch {
        // Ignore restricted storage.
      }
      const res = await props.providerBridge.syncMiaoAccountWallet()
      setMiaoWallet(res)
      if (res.connected) {
        if (res.newly_synced && !view().running) {
          try {
            sessionStorage.setItem("miao.desktop.autoPickWalletModel", "1")
          } catch {
            // Ignore restricted storage.
          }
          await effectiveProviderBridge().reloadEngine()
          return
        }
        await refreshProviderAndModelCatalog()
        const picked = pickAutoSyncedWalletModel(res, catalog(), modelValue(), rowValue, pendingForcePick)
        if (picked) {
          await pickModelValue(picked)
        }
      }
    } catch {
      // Wallet sync is best-effort and should never block the workspace.
    } finally {
      setMiaoWalletBusy(false)
    }
  }

  const loginMiaoWalletGithub = async () => {
    if (miaoWalletBusy()) return
    setMiaoWalletBusy(true)
    try {
      const res = await props.providerBridge.loginMiaoAccountGithub()
      setMiaoWallet(res)
      if (res.connected) {
        try {
          sessionStorage.setItem("miao.desktop.autoPickWalletModel", "1")
        } catch {
          // Ignore restricted storage.
        }
        await effectiveProviderBridge().reloadEngine()
        return
      }
    } catch {
      setProvidersOpen(true)
    } finally {
      setMiaoWalletBusy(false)
    }
  }

  let lastWalletFocusRefreshAt = 0
  onMount(() => {
    const refreshOnReturn = () => {
      if (document.visibilityState === "hidden") return
      if (!miaoWallet()?.connected) return
      const now = Date.now()
      if (now - lastWalletFocusRefreshAt < 5000) return
      lastWalletFocusRefreshAt = now
      void refreshMiaoWallet(false)
    }
    window.addEventListener("focus", refreshOnReturn)
    document.addEventListener("visibilitychange", refreshOnReturn)
    onCleanup(() => {
      window.removeEventListener("focus", refreshOnReturn)
      document.removeEventListener("visibilitychange", refreshOnReturn)
    })
  })

  let miaoWalletInitialSyncDone = false
  createEffect(() => {
    if (miaoWalletInitialSyncDone) return
    miaoWalletInitialSyncDone = true
    void refreshMiaoWallet(false)
    if (props.onGetRemoteControlStatus) {
      void props.onGetRemoteControlStatus().then(setRemoteControl).catch(() => {})
    }
  })

  const toggleRemoteControl = async () => {
    if (!props.onSetRemoteControlEnabled || remoteControlBusy()) return
    const next = !remoteControl()?.enabled
    setRemoteControlBusy(true)
    setError(undefined)
    try {
      const updated = await props.onSetRemoteControlEnabled(next)
      setRemoteControl(updated)
    } catch (cause) {
      fail(cause)
    } finally {
      setRemoteControlBusy(false)
    }
  }

  createEffect(() => {
    const wallet = miaoWallet()
    const models = catalog()
    if (!wallet?.connected || models.length === 0) return
    const picked = pickAutoSyncedWalletModel(wallet, models, modelValue(), rowValue, false)
    if (picked) {
      void pickModelValue(picked)
    }
  })

  const refreshUsageMetrics = async (sessionID = selected(), options?: { includeGlobal?: boolean }) => {
    const includeGlobal = options?.includeGlobal ?? true
    await Promise.all([
      sessionID ? reader.usage(sessionID).then(setUsageData).catch(() => {}) : Promise.resolve(),
      includeGlobal ? reader.usageHourly(24).then(setHourlyUsage).catch(() => {}) : Promise.resolve(),
      includeGlobal
        ? reader
            .quota()
            .then((q) => {
              if (!q?.pending) setPlanQuota(q)
            })
            .catch(() => {})
        : Promise.resolve(),
      includeGlobal
        ? props.providerBridge
            .syncMiaoAccountWallet()
            .then((w) => {
              if (w.connected || w.source === "none") setMiaoWallet(w)
            })
            .catch(() => {})
        : Promise.resolve(),
    ])
  }

  const refreshInspectorAux = async (sessionID = selected(), options?: { includeGlobal?: boolean }) => {
    await Promise.all([
      sessionID ? reader.state(sessionID).then(setSessionStateDoc).catch(() => {}) : Promise.resolve(),
      sessionID ? reader.jobs(sessionID).then(setJobsData).catch(() => {}) : Promise.resolve(),
      sessionID ? reader.children(sessionID).then(setChildSessions).catch(() => setChildSessions([])) : Promise.resolve(),
      refreshUsageMetrics(sessionID, options),
    ])
  }

  // Track revisions already hydrated when opening a session so replaying
  // historical events never triggers a storm of redundant VCS/usage/quota RPCs.
  let hydratedStateRev = 0
  let hydratedUsageRev = 0
  let hydratedVcsRev = 0

  createEffect(() => {
    const sessionID = selected()
    const rev = view().stateRevision
    if (!sessionID || !live() || rev === 0 || rev <= hydratedStateRev) return
    hydratedStateRev = rev
    void reader.state(sessionID).then(setSessionStateDoc).catch(() => {})
  })

  createEffect(() => {
    const sessionID = selected()
    const rev = view().usageRevision
    if (!sessionID || !live() || rev === 0 || rev <= hydratedUsageRev) return
    hydratedUsageRev = rev
    void refreshUsageMetrics(sessionID, { includeGlobal: true })
  })

  createEffect(() => {
    const sessionID = selected()
    const dirty = view().vcsDirtySignal
    if (!sessionID || !live() || dirty === 0 || dirty <= hydratedVcsRev) return
    hydratedVcsRev = dirty
    void refreshVcs(sessionID)
    void refreshInspectorAux(sessionID, { includeGlobal: false })
  })

  let detach: (() => void) | undefined
  let detachProgress: (() => void) | undefined
  let openSeq = 0
  const cachedSessionEvents = new Map<string, EngineEvent[]>()
  const rememberSessionEvents = (sessionID: string, list: EngineEvent[]) => {
    cachedSessionEvents.delete(sessionID)
    cachedSessionEvents.set(sessionID, list)
    if (cachedSessionEvents.size > 24) {
      const oldest = cachedSessionEvents.keys().next().value
      if (oldest) cachedSessionEvents.delete(oldest)
    }
  }

  const open = async (session: EngineSessionSummary, options?: { skipWorkspaceSync?: boolean }) => {
    setActiveAcpSessionId(undefined)
    setSelectedAcpAgentId(undefined)
    if (
      !options?.skipWorkspaceSync &&
      session.location &&
      props.workspace &&
      !sameWorkspacePath(session.location, props.workspace) &&
      !props.switchingWorkspace
    ) {
      batch(() => {
        setLoadingSession(true)
        setSelected(session.id)
        setEvents([])
        setState(undefined)
      })
      props.onActivateSessionWorkspace(session.location, session.id)
      return
    }
    const seq = ++openSeq
    detach?.()
    detach = undefined
    detachProgress?.()
    detachProgress = undefined
    const cached = cachedSessionEvents.get(session.id)
    const cachedTail = cached?.at(-1)?.seq ?? 0
    const hasCached = hasCachedTranscript(cached)
    batch(() => {
      setDraftGroupId(undefined)
      setFinishedSessions((prev) => {
        if (!prev.has(session.id)) return prev
        const next = new Set(prev)
        next.delete(session.id)
        return next
      })
      setPendingQueue([])
      setEditingInput(undefined)
      setMentions([])
      setMentionDismissed(undefined)
      setLoadingSession(!hasCached)
      setSelected(session.id)
      setState(undefined)
      setEvents(cached ?? [])
      setStreamingText("")
      setStreamingThinking("")
      resetLiveProgress()
      setLive(false)
      setError(undefined)
      setSessionStateDoc(undefined)
      setChildSessions([])
      setSelectedDiffPath(undefined)
      setSelectedDiff(undefined)
    })
    scrollToBottom(true)
    hydratedStateRev = 0
    hydratedUsageRev = 0
    hydratedVcsRev = 0

    // Fetch snapshot and committed history in parallel once, instead of
    // replaying every historical event one-by-one over SSE.
    const [opened, fetchedEvents] = await Promise.all([
      reader.snapshot(session.id).catch((cause: unknown) => {
        if (seq === openSeq) fail(cause)
        return undefined
      }),
      reader.events(session.id, cachedTail).catch((cause: unknown) => {
        if (seq === openSeq) fail(cause)
        return undefined
      }),
    ])
    if (seq !== openSeq) return
    if (opened) {
      setState(opened)
      setSelectedVariant(opened.modelSelection?.variant)
      if (opened.mode) setMode(opened.mode)
      if (opened.modelSelection?.model && opened.modelSelection.model !== "model") {
        recordSessionModelInHistory(opened.modelSelection.protocol, opened.modelSelection.model)
      } else {
        void applyRememberedModelIfNeeded(session.id, opened)
      }
    } else {
      void applyRememberedModelIfNeeded(session.id, undefined)
    }

    const after = opened?.clearedThrough ?? 0
    let hydrated = cached ? cached.filter((event) => event.seq > after) : []
    if (cached && after > 0 && cachedTail < after) {
      const freshAfterClear = await reader.events(session.id, after).catch((cause: unknown) => {
        if (seq === openSeq) fail(cause)
        return undefined
      })
      if (seq !== openSeq) return
      hydrated = freshAfterClear ?? []
    } else if (fetchedEvents && fetchedEvents.length > 0) {
      const seen = new Set(hydrated.map((event) => event.seq))
      hydrated = [...hydrated, ...fetchedEvents.filter((event) => event.seq > after && !seen.has(event.seq))]
    }
    batch(() => {
      if (fetchedEvents !== undefined || cached !== undefined) {
        setEvents(hydrated)
        rememberSessionEvents(session.id, hydrated)
      }
      // Paint transcript immediately before attaching live SSE & background inspector RPCs.
      setLoadingSession(false)
    })
    scrollToBottom(true)
    const initialView = view()
    hydratedStateRev = initialView.stateRevision
    hydratedUsageRev = initialView.usageRevision
    hydratedVcsRev = initialView.vcsDirtySignal

    // Never advance the SSE resume cursor past the highest event we actually
    // hydrated; otherwise events committed between the parallel `events()` and
    // `snapshot()` responses (such as `message.committed` / `run.finished`)
    // would be skipped and leave the session stuck in "thinking".
    const tailSeq = Math.max(after, hydrated.at(-1)?.seq ?? 0)
    // Rebuilding the seq set per merge costs O(history) on every SSE event;
    // cache it against the current array and rebuild only after a wholesale
    // replace (hydrate, revert, clear) swaps in a different array.
    let dedupCache: { source: EngineEvent[]; seqs: Set<number> } | undefined
    const merge = (incoming: EngineEvent[]) =>
      setEvents((current) => {
        if (dedupCache?.source !== current) {
          dedupCache = { source: current, seqs: new Set(current.map((event) => event.seq)) }
        }
        const cache = dedupCache
        const filtered = incoming.filter((event) => !cache.seqs.has(event.seq))
        if (filtered.length === 0) return current
        for (const event of filtered) cache.seqs.add(event.seq)
        const next = [...current, ...filtered]
        rememberSessionEvents(session.id, next)
        return next
      })
    // Live SSE delivers one event at a time and each merge walks the whole
    // history, so accumulate for a tick and flush once per batch.
    let pendingEvents: EngineEvent[] = []
    let mergeFlush: ReturnType<typeof setTimeout> | undefined
    const queueMerge = (event: EngineEvent) => {
      pendingEvents.push(event)
      if (mergeFlush !== undefined) return
      mergeFlush = setTimeout(() => {
        mergeFlush = undefined
        if (seq !== openSeq) {
          pendingEvents = []
          return
        }
        const batch = pendingEvents
        pendingEvents = []
        if (batch.length > 0) merge(batch)
      }, 16)
    }

    let acceptingStream = initialView.running

    const unsubscribe = await reader
      .subscribe(
        session.id,
        (event) => {
          if (seq !== openSeq) return
          if (event.seq > after) queueMerge(event)
          if (event.kind === "run.started" || event.kind === "provider.started") {
            acceptingStream = true
            setStreamingText("")
            setStreamingThinking("")
            setLivePhase("waiting")
            setLiveToolName(undefined)
            setLiveToolArgBytes(0)
            setLiveToolOutputLine(undefined)
          } else if (event.kind === "tool.started" || event.kind === "tool.dispatched") {
            setLivePhase("waiting")
            setLiveToolName(undefined)
            setLiveToolArgBytes(0)
            setLiveToolOutputLine(undefined)
          } else if (event.kind === "tool.completed") {
            setLiveToolOutputLine(undefined)
          } else if (
            event.kind === "run.finished" ||
            event.kind === "stop" ||
            (event.kind === "message.committed" && (event.data as { role?: string })?.role === "assistant")
          ) {
            // Stop accepting trailing ephemeral deltas once the assistant message
            // commits or the run finishes so late chunks never leave a phantom
            // second bubble beneath the final answer.
            acceptingStream = false
            setStreamingText("")
            setStreamingThinking("")
            resetLiveProgress()
          }
          if (
            event.kind === "input.admitted" ||
            event.kind === "input.promoted" ||
            event.kind === "input.cancelled" ||
            event.kind === "input.edited" ||
            event.kind === "run.finished"
          ) {
            void refreshPendingInputs(session.id)
          }
          if (event.kind === "run.finished") {
            touchSessionTimestamp(session.id, event.recorded_at_ms ?? Date.now())
            void refreshSessions().catch(() => {})
          }
        },
        tailSeq,
      )
      .catch((cause: unknown) => {
        if (seq === openSeq) fail(cause)
        return undefined
      })
    if (seq !== openSeq) {
      unsubscribe?.()
      return
    }
    detach = unsubscribe
    detachProgress = reader.subscribeProgress(session.id, (event) => {
      if (seq !== openSeq) return
      if (!acceptingStream && !view().running) return
      const delta = progressDeltaText(event)
      if (delta) setStreamingText((current) => current + delta)
      const reasoning = progressReasoningDeltaText(event)
      if (reasoning) setStreamingThinking((current) => current + reasoning)
      const update = extractLiveProgressUpdate(event)
      if (!update) return
      if (update.phase) setLivePhase(update.phase)
      if (update.toolName) setLiveToolName(update.toolName)
      if (update.toolArgBytes) setLiveToolArgBytes((prev) => prev + update.toolArgBytes!)
      if (update.toolOutputLine) setLiveToolOutputLine(update.toolOutputLine)
    })
    setLive(Boolean(unsubscribe))
    void refreshInspectorAux(session.id, { includeGlobal: false })
    void refreshVcs(session.id)
    void refreshPendingInputs(session.id)
    void refreshRecoveries(session.id)
  }

  const closeSelected = () => {
    openSeq += 1
    detach?.()
    detach = undefined
    detachProgress?.()
    detachProgress = undefined
    setLoadingSession(false)
    setStreamingText("")
    setStreamingThinking("")
    setSelected(undefined)
    setState(undefined)
    setEvents([])
    setPendingQueue([])
    setEditingInput(undefined)
    setMentions([])
    setMentionDismissed(undefined)
    setLive(false)
    setError(undefined)
    setSessionStateDoc(undefined)
    setChildSessions([])
    setSelectedDiffPath(undefined)
    setSelectedDiff(undefined)
  }

  const refreshSessions = async () => {
    const list = await reader.sessions({ includeArchived: true })
    const activeNow = selected()
    const newlyFinished: string[] = []
    const nowRunning: string[] = []
    for (const item of list) {
      const running = Boolean(item.activeRun)
      const wasRunning = prevActiveRuns.get(item.id) === true
      if (wasRunning && !running && item.id !== activeNow) newlyFinished.push(item.id)
      if (running) nowRunning.push(item.id)
      prevActiveRuns.set(item.id, running)
    }
    if (newlyFinished.length > 0 && notifyEnabled()) {
      for (const id of newlyFinished) {
        const finishedItem = list.find((entry) => entry.id === id)
        const title = displayTitle(finishedItem?.title, finishedItem?.preview)
        props.onNotify?.("miao", desktop.t("notify.bgFinished", { title }))
      }
    }
    if (newlyFinished.length > 0 || nowRunning.length > 0) {
      setFinishedSessions((prev) => {
        let changed = false
        const next = new Set(prev)
        for (const id of nowRunning) {
          if (next.delete(id)) changed = true
        }
        for (const id of newlyFinished) {
          if (!next.has(id)) {
            next.add(id)
            changed = true
          }
        }
        return changed ? next : prev
      })
    }
    setSessions(list)
    return list
  }

  // Enter an unsaved blank draft without persisting an empty session row in SQLite
  // or adding a placeholder item to the sidebar (matches iOS `#3637`).
  const startNewDraft = (groupId?: string) => {
    closeSelected()
    setActiveAcpSessionId(undefined)
    setSelectedAcpAgentId(undefined)
    setAcpModelMenuOpen(false)
    setAcpThoughtMenuOpen(false)
    setDraftGroupId(groupId)
    queueMicrotask(() => composer?.focus())
  }

  const startAcpChat = (agentId: string) => {
    closeSelected()
    setActiveAcpSessionId(undefined)
    setSelectedAcpAgentId(agentId)
    setAcpMenuOpen(false)
    setAcpModelMenuOpen(false)
    setAcpThoughtMenuOpen(false)
    setError(undefined)
    void ensureAcpAgentMeta(agentId)
    queueMicrotask(() => composer?.focus())
  }

  const openAcpSession = (session: AcpExternalSession) => {
    closeSelected()
    setActiveAcpSessionId(session.id)
    setSelectedAcpAgentId(session.agentId)
    setAcpMenuOpen(false)
    setAcpModelMenuOpen(false)
    setAcpThoughtMenuOpen(false)
    setError(undefined)
    void ensureAcpAgentMeta(session.agentId)
    scrollToBottom(true)
  }

  const ensureSession = async (initialPrompt?: string): Promise<string | undefined> => {
    const existing = selected()
    if (existing) return existing
    const id = `ses_${crypto.randomUUID().replaceAll("-", "").slice(0, 24)}`
    const targetGroupId = draftGroupId()
    const title = initialSessionTitle(initialPrompt)
    try {
      await reader.initialize(id, title)
    } catch (cause) {
      fail(cause)
      return undefined
    }
    if (targetGroupId) {
      updateGroupState((prev) => assignSessionToGroup(prev, id, targetGroupId))
      setDraftGroupId(undefined)
    }
    await applyRememberedModelIfNeeded(id)
    if (mode() !== "build") {
      await reader.setMode(id, mode()).catch(() => {})
    }
    const list = await refreshSessions().catch(() => sessions())
    await open(
      list.find((session) => session.id === id) ?? {
        id,
        title,
        updatedAt: Date.now(),
        pinned: false,
        archived: false,
        location: props.workspace,
      },
      { skipWorkspaceSync: true },
    )
    return selected()
  }

  const forkCurrentSession = async (sourceID = selected()) => {
    if (!sourceID || forking()) return
    const targetID = `ses_${crypto.randomUUID().replaceAll("-", "").slice(0, 24)}`
    const source = sessions().find((item) => item.id === sourceID)
    const sourceGroupId = groupState().assignments[sourceID]
    const baseTitle = displayTitle(source?.title || state()?.title, source?.preview)
      .replace(/\s*(?:·\s*(?:分支|Fork)|\((?:分支|Fork)\))\s*$/i, "")
      .trim() || (desktop.isZh() ? "新的任务" : "New Task")
    const forkTitle = desktop.isZh() ? `${baseTitle} · 分支` : `${baseTitle} · Fork`
    setForking(true)
    try {
      await reader.fork(sourceID, targetID)
      await reader.rename(targetID, forkTitle).catch(() => {})
      if (sourceGroupId) {
        updateGroupState((prev) => assignSessionToGroup(prev, targetID, sourceGroupId))
      }
      touchSessionTimestamp(targetID)
      const list = await refreshSessions()
      const created = list.find((item) => item.id === targetID)
      if (created) await open(created)
    } catch (cause) {
      fail(cause)
    } finally {
      setForking(false)
    }
  }

  const prepareAttachment = async (input: DesktopAttachment): Promise<DesktopAttachment> => {
    const mime = inferAttachmentMime(input.name, input.mime)
    const size = input.size ?? (input.data ? base64ByteLength(input.data) : 0)
    if (isInlineImageMime(mime)) {
      if (!input.data) {
        throw new AttachmentError(size > IMAGE_INPUT_MAX_BYTES ? "image_input_too_large" : "read_failed", input.name)
      }
      const normalized = await normalizeImageAttachment({ name: input.name, mime, data: input.data })
      return { name: input.name, mime: normalized.mime, data: normalized.data }
    }
    const classified = classifyDesktopAttachment({ name: input.name, type: mime, size })
    if (classified.mode === "inline") {
      if (!input.data) throw new AttachmentError("read_failed", input.name)
      return { name: input.name, mime: classified.mime, data: input.data }
    }
    const officeText =
      isExtractableOfficeMime(classified.mime) && input.data && size <= OFFICE_EXTRACT_MAX_BYTES
        ? await extractOfficeText(input.name, input.data).catch(() => undefined)
        : undefined
    if (input.localPath) {
      return {
        name: input.name,
        mime: classified.mime,
        localPath: input.localPath,
        ...(officeText ? { extractedText: officeText } : {}),
      }
    }
    if (!input.data) throw new AttachmentError("read_failed", input.name)
    if (size > MAX_LOCAL_ATTACHMENT_BYTES) throw new AttachmentError("attachment_too_large")
    if (!props.onSaveAttachment) throw new AttachmentError("unsupported")
    const localPath = await props.onSaveAttachment(input.name, input.data)
    return {
      name: input.name,
      mime: classified.mime,
      localPath,
      ...(officeText ? { extractedText: officeText } : {}),
    }
  }

  const addAttachments = (incoming: DesktopAttachment[]) => {
    if (incoming.length === 0) return
    const limit = attachmentBatchError(attached(), incoming)
    if (limit) throw new AttachmentError(limit)
    setAttached((current) => [...current, ...incoming])
  }

  const openAttachmentPicker = async () => {
    resetImeGuards()
    if (props.onPickAttachments) {
      try {
        const picked = await props.onPickAttachments()
        resetImeGuards()
        if (attached().length + picked.length > MAX_ATTACHMENTS) throw new AttachmentError("too_many")
        const prepared = await Promise.all(picked.map(prepareAttachment))
        addAttachments(prepared)
      } catch (cause) {
        fail(cause)
      }
      return
    }
    fileInput?.click()
  }

  const attach = async (files: FileList) => {
    resetImeGuards()
    try {
      if (attached().length + files.length > MAX_ATTACHMENTS) throw new AttachmentError("too_many")
      const next: DesktopAttachment[] = []
      for (const file of Array.from(files)) {
        const mime = inferAttachmentMime(file.name, file.type)
        if (isInlineImageMime(mime) && file.size > IMAGE_INPUT_MAX_BYTES) {
          throw new AttachmentError("image_input_too_large")
        }
        if (file.size > MAX_LOCAL_ATTACHMENT_BYTES) throw new AttachmentError("attachment_too_large")
        const data = await readFileBase64(file)
        next.push(await prepareAttachment({ name: file.name, mime, size: file.size, data }))
      }
      addAttachments(next)
    } catch (cause) {
      fail(cause)
    }
  }

  const togglePin = async (session: EngineSessionSummary) => {
    try {
      await reader.pin(session.id, !session.pinned)
      await refreshSessions()
    } catch (cause) {
      fail(cause)
    }
  }

  const toggleArchive = async (session: EngineSessionSummary) => {
    try {
      await reader.archive(session.id, !session.archived)
      await refreshSessions()
      if (session.id === selected() && !session.archived) closeSelected()
    } catch (cause) {
      fail(cause)
    }
  }

  const confirmDialog = async () => {
    const current = dialog()
    if (!current) return
    setDialog(undefined)
    if (current.kind === "rename") {
      const title = current.title.trim()
      if (!title || title === current.session.title) return
      try {
        await reader.rename(current.session.id, title)
        await refreshSessions()
        if (current.session.id === selected()) setState((previous) => (previous ? { ...previous, title } : previous))
      } catch (cause) {
        fail(cause)
      }
      return
    }
    try {
      await reader.remove(current.session.id)
      cachedSessionEvents.delete(current.session.id)
      updateGroupState((prev) => assignSessionToGroup(prev, current.session.id, undefined))
      if (current.session.id === selected()) closeSelected()
      await refreshSessions()
    } catch (cause) {
      fail(cause)
    }
  }

  const recordUsedModel = (binding: StoredModelBinding, bumpCount = true) => {
    setPreferredModel(binding)
    saveLastModel(binding)
    setModelHistory((prev) => {
      const next = upsertModelHistory(prev, binding, bumpCount)
      saveModelHistory(next)
      return next
    })
  }

  const recordSessionModelInHistory = (protocol: string, model: string) => {
    if (!model || model === "model" || model === "unavailable/model") return
    const matched = resolveCatalogMatch({ protocol, model }, catalog())
    const entry =
      (matched ? bindingFromCatalogRow(matched) : undefined) ??
      bindingFromValue(`${protocol}|${model}|`, catalog())
    if (!entry) return
    setModelHistory((prev) => {
      const next = upsertModelHistory(prev, entry, false)
      saveModelHistory(next)
      return next
    })
    if (!preferredModel()) {
      setPreferredModel(entry)
      saveLastModel(entry)
    }
  }

  const removeHistoryEntry = (entry: StoredModelBinding) => {
    setModelHistory((prev) => {
      const next = removeModelFromHistory(prev, entry)
      saveModelHistory(next)
      return next
    })
  }

  const clearModelHistory = () => {
    setModelHistory([])
    saveModelHistory([])
  }

  const applyRememberedModelIfNeeded = async (sessionID: string, currentState?: EngineSessionState) => {
    const activeSelection = currentState?.modelSelection
    if (activeSelection?.model && activeSelection.model !== "model" && activeSelection.model !== "unavailable/model") {
      return
    }
    const remembered = preferredModel()
    if (!remembered) return
    const matched = resolveCatalogMatch(remembered, catalog())
    const protocol = (matched && typeof matched.protocol === "string" ? matched.protocol : remembered.protocol).trim()
    const model = (matched && typeof matched.model === "string" ? matched.model : remembered.model).trim()
    const routeId =
      (matched && typeof matched.route_id === "string" && matched.route_id ? matched.route_id : remembered.route_id) ||
      undefined
    if (!protocol || !model) return
    const variants = Array.isArray(matched?.variants) ? matched.variants : []
    const variant = selectedVariant() && variants.includes(selectedVariant()!) ? selectedVariant() : undefined
    try {
      await reader.selectModel(sessionID, {
        protocol,
        model,
        route_id: routeId,
        ...(variant ? { variant } : {}),
      })
      if (selected() === sessionID) {
        await reader.snapshot(sessionID).then(setState).catch(() => {})
      }
    } catch {}
  }

  // Hydrate model history from workspace's 24h usage ledger so models used previously appear automatically
  createEffect(() => {
    const models = hourlyUsage()?.models
    const cat = catalog()
    if (!models || models.length === 0) return
    setModelHistory((prev) => {
      const next = mergeHistoryFromHourlyModels(prev, models, cat)
      if (next !== prev) saveModelHistory(next)
      return next
    })
  })

  // Apply remembered default model once catalog arrives if the opened session has no explicit model yet
  createEffect(() => {
    const cat = catalog()
    const sessionID = selected()
    const current = state()
    if (cat.length === 0 || !sessionID) return
    if (current?.modelSelection?.model && current.modelSelection.model !== "model") return
    if (preferredModel()) void applyRememberedModelIfNeeded(sessionID, current)
  })

  const modelValue = () => {
    const current = state()?.modelSelection
    if (current && current.model && current.model !== "model") {
      const matched = resolveCatalogMatch(
        { protocol: current.protocol, model: current.model, route_id: current.route_id },
        catalog(),
      )
      return matched ? rowValue(matched) : `${current.protocol}|${current.model}|${current.route_id ?? ""}`
    }
    const remembered = preferredModel()
    if (!remembered) return ""
    const matched = resolveCatalogMatch(remembered, catalog())
    return matched ? rowValue(matched) : remembered.value
  }

  const activeProvider = createMemo(() => {
    const cat = catalog()
    const current = state()?.modelSelection
    if (current && current.model && current.model !== "model" && current.model !== "unavailable/model") {
      const fromRoute = current.route_id ? splitProviderAndModel(current.route_id).provider : undefined
      if (fromRoute) return fromRoute
      const matched = resolveCatalogMatch(
        { protocol: current.protocol, model: current.model, route_id: current.route_id },
        cat,
      )
      const fromCatalog = matched ? bindingFromCatalogRow(matched)?.provider : undefined
      if (fromCatalog) return fromCatalog
      const fromModel = splitProviderAndModel(current.model).provider
      if (fromModel) return fromModel
    }
    const remembered = preferredModel()
    if (remembered) {
      if (remembered.provider) return remembered.provider
      const matched = resolveCatalogMatch(remembered, cat)
      const fromCatalog = matched ? bindingFromCatalogRow(matched)?.provider : undefined
      if (fromCatalog) return fromCatalog
      const fromKey = splitProviderAndModel(remembered.model_key ?? remembered.route_id ?? remembered.model).provider
      if (fromKey) return fromKey
    }
    const viewModel = view().model
    if (viewModel) {
      const fromModel = splitProviderAndModel(viewModel).provider
      if (fromModel) return fromModel
      const matched = resolveCatalogMatch({ protocol: "", model: viewModel }, cat)
      const fromCatalog = matched ? bindingFromCatalogRow(matched)?.provider : undefined
      if (fromCatalog) return fromCatalog
    }
    return undefined
  })

  const activeCatalogRow = createMemo(() => {
    const cat = catalog()
    const current = state()?.modelSelection
    if (current && current.model && current.model !== "model" && current.model !== "unavailable/model") {
      return resolveCatalogMatch({ protocol: current.protocol, model: current.model, route_id: current.route_id }, cat)
    }
    const remembered = preferredModel()
    if (!remembered) return undefined
    return resolveCatalogMatch(remembered, cat)
  })

  const effortOrder = (name: string) => {
    const rank: Record<string, number> = {
      minimal: 0,
      low: 1,
      medium: 2,
      high: 3,
      xhigh: 4,
      max: 5,
    }
    return rank[name.toLowerCase()] ?? 100
  }

  const activeModelVariants = createMemo(() => {
    const list = activeCatalogRow()?.variants
    if (!Array.isArray(list)) return []
    return list
      .filter((item): item is string => typeof item === "string" && item.length > 0)
      .slice()
      .sort((a, b) => effortOrder(a) - effortOrder(b) || a.localeCompare(b))
  })

  const formatEffortLabel = (variant: string | undefined) => {
    if (!variant) return desktop.t("composer.effortDefault")
    const lower = variant.toLowerCase()
    if (desktop.isZh()) {
      if (lower === "low") return "低"
      if (lower === "medium") return "中"
      if (lower === "high") return "高"
      if (lower === "xhigh") return "极高"
      if (lower === "max") return "最大"
      if (lower === "minimal") return "极低"
    }
    return variant
  }

  const selectVariant = async (next: string | undefined) => {
    setEffortMenuOpen(false)
    setSelectedVariant(next)
    rememberEffort(next)
    const sessionID = selected()
    if (!sessionID) return
    const row = activeCatalogRow()
    const bound = state()?.modelSelection
    const protocol = (
      bound?.protocol ||
      (typeof row?.protocol === "string" ? row.protocol : "") ||
      preferredModel()?.protocol ||
      ""
    ).trim()
    const model = (
      (bound?.model && bound.model !== "model" ? bound.model : "") ||
      (typeof row?.model === "string" ? row.model : "") ||
      preferredModel()?.model ||
      ""
    ).trim()
    const routeId =
      bound?.route_id ||
      (typeof row?.route_id === "string" && row.route_id ? row.route_id : undefined) ||
      preferredModel()?.route_id ||
      undefined
    if (!protocol || !model) return
    try {
      await reader.selectModel(sessionID, {
        protocol,
        model,
        route_id: routeId,
        ...(next ? { variant: next } : {}),
      })
      await reader.snapshot(sessionID).then(setState).catch(fail)
    } catch (cause) {
      fail(cause)
    }
  }

  const pickModelValue = async (value: string, fallback?: StoredModelBinding) => {
    const binding = bindingFromValue(value, catalog(), fallback)
    if (!binding || !binding.protocol || !binding.model) return
    recordUsedModel(binding, true)
    const matched = resolveCatalogMatch(binding, catalog())
    const nextVariants = Array.isArray(matched?.variants) ? matched.variants : []
    const nextVariant = selectedVariant() && nextVariants.includes(selectedVariant()!) ? selectedVariant() : undefined
    if (nextVariant !== selectedVariant()) setSelectedVariant(nextVariant)
    const sessionID = selected()
    if (!sessionID) return
    try {
      await reader.selectModel(sessionID, {
        protocol: binding.protocol,
        model: binding.model,
        route_id: binding.route_id || undefined,
        ...(nextVariant ? { variant: nextVariant } : {}),
      })
      await reader.snapshot(sessionID).then(setState).catch(fail)
    } catch (cause) {
      fail(cause)
    }
  }

  const switchMode = async (next: "build" | "plan") => {
    setMode(next)
    const sessionID = selected()
    if (!sessionID) return
    try {
      await reader.setMode(sessionID, next)
    } catch (cause) {
      fail(cause)
    }
  }

  const handoffCandidates = createMemo(() =>
    rankHandoffCandidates({
      currentModel: state()?.modelSelection?.model ?? preferredModel()?.model,
      currentValue: modelValue(),
      history: modelHistory(),
      catalog: catalog(),
      limit: 6,
    }),
  )

  const executeModelHandoff = async (candidate: HandoffCandidate, sendContinue: boolean) => {
    const previousModel = activeModelLabel()
    const targetMode = handoffTargetMode()
    setHandoffMenuOpen(false)
    await pickModelValue(candidate.value)
    if (mode() !== targetMode) {
      await switchMode(targetMode)
      if (targetMode === "build" && activeGuardrail() === "plan") {
        await selectGuardrailTier("ask")
      }
    }
    if (!sendContinue) return
    const prompt = buildHandoffPrompt({
      fromModel: previousModel,
      toModel: candidate.model,
      targetMode,
      isZh: desktop.isZh(),
    })
    await submit(prompt)
  }

  const toggleAutoApprove = async () => {
    const next = !autoApprove()
    try {
      await reader.setAutoApprove(next)
      setAutoApprove(next)
    } catch (cause) {
      fail(cause)
    }
  }

  const selectGuardrailTier = async (tier: GuardrailTier, options?: { forceSync?: boolean }) => {
    setGuardrailMenuOpen(false)
    const seq = ++guardrailSeq
    const prev = {
      mode: mode(),
      autoApprove: autoApprove(),
      sandbox: sandboxEnabled(),
    }
    const target = guardrailToEngineSettings(tier)
    // Apply all three signals atomically so switching (e.g. plan -> assist/full or
    // ask -> full) never flickers through intermediate tiers like "ask".
    batch(() => {
      setMode(target.mode)
      setAutoApprove(target.autoApprove)
      setSandboxEnabled(target.sandbox)
    })
    try {
      localStorage.setItem("miao.desktop.accessTier", tier)
    } catch {
      // Ignore storage write errors in restricted webviews.
    }
    try {
      if (target.mode !== prev.mode) {
        const sessionID = selected()
        if (sessionID) await reader.setMode(sessionID, target.mode)
      }
      if (seq !== guardrailSeq) return
      // Always push autoApprove until engine state matches target.autoApprove so
      // startup sync and rapid clicks cannot drift, while avoiding redundant full
      // config reloads when toggling sandbox-only tiers (assist <-> full).
      if (options?.forceSync || syncedAutoApprove !== target.autoApprove) {
        await reader.setAutoApprove(target.autoApprove)
        syncedAutoApprove = target.autoApprove
        if (seq !== guardrailSeq) return
      }
      // Apply sandbox after setAutoApprove because set_auto_approve reloads policy from disk.
      // On Windows, AppContainer cannot access \Device\Null (breaking MSYS/git-bash), so keep OS sandbox off on Windows.
      const isWindows = props.appInfo?.platform === "windows"
      await reader.setSandbox(isWindows ? false : target.sandbox).catch(() => {})
    } catch (cause) {
      if (seq === guardrailSeq) {
        batch(() => {
          setMode(prev.mode)
          setAutoApprove(prev.autoApprove)
          setSandboxEnabled(prev.sandbox)
        })
        fail(cause)
      }
    }
  }

  const guardrailLabel = (tier: GuardrailTier) => {
    if (tier === "plan") return desktop.t("guardrail.plan")
    if (tier === "assist") return desktop.t("guardrail.assist")
    if (tier === "full") return desktop.t("guardrail.full")
    return desktop.t("guardrail.ask")
  }

  const guardrailDescription = (tier: GuardrailTier) => {
    if (tier === "plan") return desktop.t("guardrail.planDesc")
    if (tier === "assist") return desktop.t("guardrail.assistDesc")
    if (tier === "full") return desktop.t("guardrail.fullDesc")
    return desktop.t("guardrail.askDesc")
  }

  const decideApproval = async (approval: PendingApproval, decision: "allow" | "allow_always" | "deny") => {
    const sessionID = selected()
    if (!sessionID || actionBusy()) return
    setActionBusy(true)
    try {
      const response = {
        request_id: approval.requestId,
        input_hash: approval.inputHash,
        policy_revision: approval.policyRevision,
        decision: decision === "deny" ? "deny" : "allow",
        ...(approval.matcher !== undefined ? { matcher: approval.matcher } : {}),
      }
      if (decision === "allow_always") await reader.approvePersistent(sessionID, response)
      else await reader.approve(sessionID, response)
    } catch (cause) {
      fail(cause)
    } finally {
      setActionBusy(false)
    }
  }

  const answerQuestion = async (question: PendingQuestion, answers: string[][]) => {
    const sessionID = selected()
    if (!sessionID || actionBusy()) return
    setActionBusy(true)
    try {
      await reader.answer(sessionID, {
        question_id: question.questionId,
        input_hash: question.inputHash,
        answers,
      })
    } catch (cause) {
      fail(cause)
    } finally {
      setActionBusy(false)
    }
  }

  const dismissQuestion = async (question: PendingQuestion) => {
    const sessionID = selected()
    if (!sessionID || actionBusy()) return
    setActionBusy(true)
    try {
      await reader.rejectQuestion(sessionID, {
        question_id: question.questionId,
        input_hash: question.inputHash,
      })
    } catch (cause) {
      fail(cause)
    } finally {
      setActionBusy(false)
    }
  }

  const submitAcpPrompt = async (rawText: string) => {
    const trimmed = rawText.trim()
    const currentAttached = attached()
    const currentMentions = mentions()
    if ((!trimmed && currentAttached.length === 0 && currentMentions.length === 0) || busy() || isAcpRunning()) return
    const agent = selectedAcpAgent()
    if (!agent) {
      setError(desktop.isZh() ? "未找到所选外部 ACP 代理，请在设置中刷新列表。" : "Selected external ACP agent is unavailable.")
      return
    }
    if (!agent.available) {
      setError(
        desktop.isZh()
          ? `本机未检测到 ${agent.label} 可执行文件（${agent.command[0] ?? agent.id}），请先安装官方 CLI 后重试。`
          : `${agent.label} binary (${agent.command[0] ?? agent.id}) was not found on PATH.`,
      )
      return
    }

    const acpAttachments = currentAttached.flatMap((item) =>
      typeof item.data === "string" && item.data.length > 0
        ? [{ data: item.data, mime: item.mime, name: item.name }]
        : [],
    )
    const turnAttachments = currentAttached.map((item) => ({
      name: item.name,
      mime: item.mime,
      ...(typeof item.data === "string" && item.mime.startsWith("image/")
        ? { previewUrl: `data:${item.mime};base64,${item.data}` }
        : {}),
    }))
    const extractedSections = currentAttached
      .filter((item) => !item.data && typeof item.extractedText === "string" && item.extractedText.trim().length > 0)
      .map((item) => `[Attachment: ${item.name}]\n${item.extractedText!.trim()}`)
    const localFiles = currentAttached.filter(
      (item): item is DesktopAttachment & { localPath: string } =>
        typeof item.localPath === "string" && item.localPath.length > 0,
    )
    const basePrompt = composePromptWithLocalAttachments(
      composePromptWithMentions(trimmed, currentMentions, {
        changedFiles: changedFilePaths(),
        artifactFiles: artifactFilePaths(),
      }),
      localFiles,
    )
    const composedPrompt = [basePrompt, ...extractedSections].filter((part) => part.trim().length > 0).join("\n\n")

    setError(undefined)
    setBusy(true)
    const existing = activeAcpSession()
    const chosenModel = selectedAcpModelId()
    const chosenThought = selectedAcpThoughtLevel()
    const chosenTier = activeAcpModelInfo().tier ?? existing?.tier
    const targetSession =
      existing ??
      createAcpExternalSession(agent, trimmed, props.workspace, {
        model: chosenModel,
        thoughtLevel: chosenThought,
        tier: chosenTier,
        fallbackTitle: currentAttached[0]?.name,
      })
    const turnId = `acpturn_${crypto.randomUUID().replaceAll("-", "").slice(0, 16)}`
    const now = Date.now()
    setAcpSessions((prev) => {
      const nextTurn = {
        id: turnId,
        prompt: trimmed,
        text: "",
        state: "running" as const,
        toolCalls: [],
        violations: [],
        ...(turnAttachments.length > 0 ? { attachments: turnAttachments } : {}),
        model: chosenModel,
        thoughtLevel: chosenThought,
        createdAt: now,
      }
      if (existing) {
        return [
          {
            ...existing,
            ...(chosenModel ? { model: chosenModel } : {}),
            ...(chosenThought ? { thoughtLevel: chosenThought } : {}),
            ...(chosenTier ? { tier: chosenTier } : {}),
            updatedAt: now,
            turns: [...existing.turns, nextTurn],
          },
          ...prev.filter((item) => item.id !== existing.id),
        ]
      }
      return [{ ...targetSession, updatedAt: now, turns: [nextTurn] }, ...prev]
    })
    setActiveAcpSessionId(targetSession.id)
    setDraft("")
    setCursorPos(0)
    setMentions([])
    setMentionDismissed(undefined)
    setAttached([])
    scrollToBottom(true)

    const updateTurn = (
      patch: Partial<AcpExternalSession["turns"][number]>,
      sessionPatch?: Partial<
        Pick<
          AcpExternalSession,
          "externalSessionId" | "honestyMatrix" | "effectivePermission" | "model" | "thoughtLevel" | "tier" | "contextUsage" | "plan"
        >
      >,
    ) => {
      setAcpSessions((prev) =>
        prev.map((item) => {
          if (item.id !== targetSession.id) return item
          return {
            ...item,
            ...(sessionPatch ?? {}),
            updatedAt: Date.now(),
            turns: item.turns.map((turn) => (turn.id === turnId ? { ...turn, ...patch } : turn)),
          }
        }),
      )
    }

    try {
      const started = await reader.acpRunStart({
        name: agent.id,
        prompt: composedPrompt,
        workspace: props.workspace,
        ceiling: guardrailToAcpCeiling(activeGuardrail()),
        external_session_id: existing?.externalSessionId,
        model: chosenModel,
        thought_level: chosenThought,
        ...(acpAttachments.length > 0 ? { attachments: acpAttachments } : {}),
      })
      setActiveAcpRunId(started.run_id)
      stopAcpPolling()
      let inFlight = false
      acpPollTimer = window.setInterval(() => {
        if (inFlight) return
        inFlight = true
        void reader
          .acpRunStatus(started.run_id)
          .then((status) => {
            if (status.models?.length || status.config_options?.length || status.tier) {
              setAcpProbeCache((prev) => {
                const prior = prev[agent.id]
                return {
                  ...prev,
                  [agent.id]: {
                    models: status.models?.length ? status.models : (prior?.models ?? []),
                    currentModel: status.model ?? prior?.currentModel,
                    configOptions: status.config_options?.length ? status.config_options : (prior?.configOptions ?? []),
                    tier: status.tier ?? prior?.tier,
                    planQuota: prior?.planQuota,
                    probedAt: Date.now(),
                  },
                }
              })
            }
            updateTurn(
              {
                text: status.text ?? "",
                state: status.state,
                toolCalls: status.tool_calls ?? [],
                violations: status.violations ?? [],
                ...(status.model ? { model: status.model } : {}),
                ...(status.thought_level ? { thoughtLevel: status.thought_level } : {}),
                ...(status.usage ? { usage: status.usage } : {}),
                error: status.error ?? undefined,
                stderrTail: status.stderr_tail ?? undefined,
              },
              {
                ...(status.session_id ? { externalSessionId: status.session_id } : {}),
                ...(status.honesty_matrix ? { honestyMatrix: status.honesty_matrix } : {}),
                ...(status.effective_permission ? { effectivePermission: status.effective_permission } : {}),
                ...(status.model ? { model: status.model } : {}),
                ...(status.thought_level ? { thoughtLevel: status.thought_level } : {}),
                ...(status.tier ? { tier: status.tier } : {}),
                ...(status.context_usage ? { contextUsage: status.context_usage } : {}),
                ...(status.plan?.length ? { plan: status.plan } : {}),
              },
            )
            if (pinnedToBottom) applyScrollBottom()
            if (status.state !== "running") {
              stopAcpPolling()
              setActiveAcpRunId(undefined)
              void refreshAcpQuota(agent.id)
              if (inspectorOpen() && inspectorTab() === "changes") {
                void refreshVcs()
              }
            }
          })
          .catch((cause) => {
            stopAcpPolling()
            setActiveAcpRunId(undefined)
            const msg = cause instanceof Error ? cause.message : String(cause)
            updateTurn({ state: "error", error: msg })
          })
          .finally(() => {
            inFlight = false
          })
      }, 150)
    } catch (cause) {
      const msg = cause instanceof Error ? cause.message : String(cause)
      updateTurn({ state: "error", error: msg })
      setError(msg)
    } finally {
      setBusy(false)
    }
  }

  const submit = async (text: string) => {
    const trimmed = text.trim()
    const currentMentions = mentions()
    if ((!trimmed && attached().length === 0 && currentMentions.length === 0) || busy()) return
    if (trimmed === "/new") {
      setDraft("")
      setMentions([])
      startNewDraft()
      return
    }
    if (activeAcpSessionId() || selectedAcpAgentId()) {
      await submitAcpPrompt(text)
      return
    }
    if (trimmed === "/resume" || trimmed.startsWith("/resume ") || trimmed === "/sessions" || trimmed.startsWith("/sessions ")) {
      const arg = trimmed.replace(/^\/(resume|sessions)\b/, "").trim()
      setDraft("")
      setMentions([])
      const matched = arg
        ? matchSessionToResume(visibleSessions(), arg, desktop.t("sidebar.newTask")) ??
          matchSessionToResume(sessions(), arg, desktop.t("sidebar.newTask"))
        : undefined
      if (matched) {
        await open(matched)
        return
      }
      setSidebarOpen(true)
      setQuery(arg)
      void refreshSessions().catch(() => {})
      window.requestAnimationFrame(() => {
        sidebarSearchInput?.focus()
        sidebarSearchInput?.select()
      })
      return
    }
    if (trimmed === "/plan") {
      setDraft("")
      await switchMode("plan")
      return
    }
    if (trimmed === "/build") {
      setDraft("")
      await switchMode("build")
      return
    }
    if (trimmed === "/create" || trimmed.startsWith("/create ")) {
      const request = trimmed.slice("/create".length).trim()
      setDraft("")
      setInspectorOpen(true)
      setInspectorTab("activity")
      if (!request) return
      await submit(buildCreatorModePrompt(request, desktop.isZh()))
      return
    }
    if (trimmed === "/fork") {
      setDraft("")
      await forkCurrentSession()
      return
    }
    if (trimmed === "/compact") {
      const sessionID = selected()
      if (!sessionID) return
      setDraft("")
      await reader.compact(sessionID).catch(fail)
      return
    }
    if (trimmed === "/clear") {
      const sessionID = selected()
      if (!sessionID) return
      setDraft("")
      try {
        await reader.clear(sessionID)
        cachedSessionEvents.delete(sessionID)
        setEvents([])
        await reader.snapshot(sessionID).then(setState).catch(fail)
      } catch (cause) {
        fail(cause)
      }
      return
    }

    const sessionSnapshots: Record<string, string> = {}
    const sessionMentions = currentMentions.filter((m) => m.kind === "session" && m.sessionId)
    if (sessionMentions.length > 0) {
      await Promise.all(
        sessionMentions.map(async (m) => {
          const sid = m.sessionId!
          const cached = cachedSessionEvents.get(sid)
          const evs = cached && cached.length > 0 ? cached : await reader.events(sid, 0).catch(() => [])
          if (evs.length > 0) rememberSessionEvents(sid, evs)
          sessionSnapshots[sid] = buildSessionReferenceSnapshot(evs, {
            sessionId: sid,
            title: m.label,
          })
        }),
      )
    }

    const currentAttached = attached()
    const inlineAttachments = currentAttached.flatMap((item) => {
      if (typeof item.data === "string") return [{ data: item.data, mime: item.mime, metadata: { name: item.name } }]
      if (item.extractedText) {
        return [{ data: utf8ToBase64(item.extractedText), mime: "text/plain", metadata: { name: item.name } }]
      }
      return []
    })
    const localFiles = currentAttached.filter(
      (item): item is DesktopAttachment & { localPath: string } =>
        typeof item.localPath === "string" && item.localPath.length > 0,
    )
    const composedPrompt = composePromptWithLocalAttachments(
      composePromptWithMentions(trimmed, currentMentions, {
        changedFiles: changedFilePaths(),
        artifactFiles: artifactFilePaths(),
        sessionSnapshots,
      }),
      localFiles,
    )
    setError(undefined)
    setBusy(true)
    try {
      // Pre-flight guard for miao.biz prepaid wallet: if balance is 0.00, do a
      // quick live sync (in case the user just topped up in the browser) and
      // block submission cleanly instead of spinning in a 429 retry loop.
      if (isMiaoWalletDepleted(miaoWallet(), activeProvider())) {
        const freshWallet = await props.providerBridge.syncMiaoAccountWallet().catch(() => miaoWallet())
        if (freshWallet && (freshWallet.connected || freshWallet.source === "none")) {
          setMiaoWallet(freshWallet)
        }
        if (isMiaoWalletDepleted(freshWallet ?? miaoWallet(), activeProvider())) {
          const accountLabel = (freshWallet ?? miaoWallet())?.user_name || "miao.biz"
          setError(desktop.t("wallet.depletedError", { account: accountLabel }))
          setInspectorTab("usage")
          setInspectorOpen(true)
          return
        }
      }
      const sessionID = await ensureSession(trimmed || currentAttached[0]?.name || composedPrompt)
      if (!sessionID) return
      await applyRememberedModelIfNeeded(sessionID, state())
      const wasRunning = view().running
      const admitted = (await reader.admit(
        sessionID,
        composedPrompt,
        inlineAttachments,
        wasRunning ? { delivery: deliveryMode() } : undefined,
      )) as { admitted_seq?: number } | undefined
      touchSessionTimestamp(sessionID)
      scrollToBottom(true)
      setDraft("")
      setCursorPos(0)
      setMentions([])
      setMentionDismissed(undefined)
      setAttached([])
      if (wasRunning) void refreshPendingInputs(sessionID)
      void refreshSessions().catch(() => {})
      // Safety net: if SSE was momentarily disconnected or missed the admitted frame,
      // hydrate committed events directly so the UI immediately leaves the welcome screen.
      const admittedSeq = typeof admitted?.admitted_seq === "number" ? admitted.admitted_seq : 0
      window.setTimeout(() => {
        if (selected() !== sessionID) return
        const latestSeq = events().at(-1)?.seq ?? 0
        if (admittedSeq > 0 && latestSeq >= admittedSeq) return
        void reader
          .events(sessionID, latestSeq)
          .then((fresh) => {
            if (selected() !== sessionID || fresh.length === 0) return
            setEvents((current) => {
              const seen = new Set(current.map((event) => event.seq))
              const added = fresh.filter((event) => !seen.has(event.seq))
              if (added.length === 0) return current
              const next = [...current, ...added]
              rememberSessionEvents(sessionID, next)
              return next
            })
          })
          .catch(() => {})
      }, 250)
    } catch (cause) {
      fail(cause)
    } finally {
      setBusy(false)
    }
  }

  const runShell = async (command: string): Promise<ShellExecutionResult> => {
    const sessionID = activeAcpSessionId()
      ? (resolveWorkspaceSessionId() ?? (await ensureSession(command)))
      : await ensureSession(command)
    if (!sessionID) return { output: "" }
    const launched = (await reader.shell(sessionID, command, 30_000)) as {
      call_id?: string
      state?: string
      stdout?: string
      stderr?: string
      result?: { output?: string; exit_code?: number; duration_ms?: number }
    }
    const callID = launched?.call_id
    if (callID && (launched.state === "pending" || launched.state === "running")) {
      for (let attempt = 0; attempt < 150; attempt += 1) {
        await new Promise((resolve) => setTimeout(resolve, 150))
        const status = await reader.shellStatus(sessionID, callID)
        if (status?.state !== "pending" && status?.state !== "running") {
          void refreshVcs(sessionID)
          const res = status?.result
          return {
            output: res?.output?.trimEnd() || "(no output)",
            exitCode: res?.exit_code,
            durationMs: res?.duration_ms,
          }
        }
      }
      return { output: "Command is still running in the background…", exitCode: undefined }
    }
    void refreshVcs(sessionID)
    if (launched?.result) {
      return {
        output: launched.result.output?.trimEnd() || "(no output)",
        exitCode: launched.result.exit_code,
        durationMs: launched.result.duration_ms,
      }
    }
    const combined = [launched?.stdout, launched?.stderr].filter(Boolean).join("\n")
    return { output: combined || JSON.stringify(launched, null, 2) }
  }

  const cycleTheme = () => {
    const order = ["system", "light", "dark"] as const
    const idx = order.indexOf(theme.colorScheme())
    theme.setColorScheme(order[(idx + 1) % order.length])
  }

  const toggleLanguage = () => {
    language.setLocale(desktop.isZh() ? "en" : "zh")
  }

  const refreshProviderAndModelCatalog = async () => {
    const [models, providers] = await Promise.all([
      reader.modelCatalog().catch(() => [] as EngineModelRow[]),
      reader.providerCatalog().catch(() => [] as EngineProviderCatalogRow[]),
    ])
    setCatalog(models)
    setProviderCatalog(providers)
  }

  const effectiveProviderBridge = createMemo<ProviderBridge>(() => ({
    ...props.providerBridge,
    reloadEngine: async () => {
      if (props.onReloadEngine) {
        await props.onReloadEngine(selected(), providersOpen())
        return
      }
      await props.providerBridge.reloadEngine()
    },
  }))

  const activeModelLabel = () => {
    const bound = state()?.modelSelection?.model
    if (bound && bound !== "model" && bound !== "unavailable/model") return bound
    if (preferredModel()?.model) return preferredModel()!.model
    if (view().model) return view().model!
    return language.t("desktop.surface.header.pickModel")
  }

  const paletteCommands = createMemo<PaletteCommand[]>(() => [
    { id: "new", label: desktop.t("sidebar.newTask"), shortcut: "Ctrl+N", run: () => startNewDraft() },
    {
      id: "resume",
      label: desktop.isZh() ? "恢复历史会话" : "Resume Session",
      hint: "/resume",
      run: () => {
        setSidebarOpen(true)
        void refreshSessions().catch(() => {})
        window.requestAnimationFrame(() => {
          sidebarSearchInput?.focus()
          sidebarSearchInput?.select()
        })
      },
    },
    {
      id: "models-search",
      label: desktop.isZh() ? "搜索并切换模型" : "Search & Switch Model",
      hint: activeModelLabel(),
      run: () => setModelPickerOpen(true),
    },
    {
      id: "providers",
      label: desktop.t("providers.title"),
      hint: desktop.t("providers.oauthSection"),
      run: () => setProvidersOpen(true),
    },
    { id: "workspace", label: desktop.t("workspace.open"), hint: props.workspace, run: () => props.onPickWorkspace(selected()) },
    {
      id: "mode-toggle",
      label: mode() === "build" ? `${desktop.t("mode.plan")} (${desktop.t("mode.planDesc")})` : `${desktop.t("mode.build")} (${desktop.t("mode.buildDesc")})`,
      run: () => void switchMode(mode() === "build" ? "plan" : "build"),
    },
    {
      id: "perm-toggle",
      label: `${desktop.t("guardrail.title")}: ${guardrailLabel(activeGuardrail())}`,
      hint: `${desktop.t("guardrail.ask")} / ${desktop.t("guardrail.assist")} / ${desktop.t("guardrail.full")}`,
      run: () => {
        const order: GuardrailTier[] = ["ask", "assist", "full", "plan"]
        const next = order[(order.indexOf(activeGuardrail()) + 1) % order.length]
        void selectGuardrailTier(next)
      },
    },
    {
      id: "notify-toggle",
      label: notifyEnabled() ? desktop.t("notify.enabled") : desktop.t("notify.disabled"),
      run: () => setNotifyEnabled(!notifyEnabled()),
    },
    {
      id: "open-mtty",
      label: desktop.t("ecosystem.mttyResumeTitle"),
      hint: buildResumeInCliCommand(selected()),
      run: () => void runShell(buildResumeInMttyCommand(props.workspace, selected())),
    },
    {
      id: "session-handoff",
      label: desktop.t("handoff.menuTitle"),
      hint: "QR · .miao-handoff.json",
      run: () => setHandoffModalOpen(true),
    },
    {
      id: "workspace-memory",
      label: desktop.t("memory.title"),
      hint: ".miao/MEMORY.md · AGENTS.md",
      run: () => openMemoryModal("memory"),
    },
    {
      id: "automations",
      label: desktop.t("automations.title"),
      hint: `${enabledAutomationCount()}`,
      run: () => setAutomationsOpen(true),
    },
    {
      id: "external-sync",
      label: desktop.t("ecosystem.syncTitle"),
      run: () => {
        setSettingsTab("sync")
        setSettingsOpen(true)
      },
    },
    { id: "sidebar", label: desktop.isZh() ? "展开 / 收起左侧栏" : "Toggle Left Sidebar", shortcut: "Ctrl+B", run: () => setSidebarOpen((v) => !v) },
    { id: "inspector", label: desktop.t("inspector.toggle"), shortcut: "Ctrl+J", run: () => setInspectorOpen((v) => !v) },
    {
      id: "settings",
      label: desktop.t("settings.title"),
      shortcut: "Ctrl+,",
      run: () => {
        setSettingsTab("general")
        setSettingsOpen(true)
      },
    },
    {
      id: "updates",
      label: desktop.t("settings.checkUpdate"),
      run: () => {
        setSettingsTab("updates")
        setSettingsOpen(true)
      },
    },
    { id: "fork", label: desktop.t("sidebar.fork"), run: () => void forkCurrentSession() },
    { id: "compact", label: desktop.t("sidebar.compact"), run: () => selected() && void reader.compact(selected()!).catch(fail) },
    { id: "clear", label: desktop.t("sidebar.clear"), run: () => void submit("/clear") },
    { id: "refresh-git", label: desktop.t("inspector.changes"), run: () => void refreshVcs() },
    { id: "theme", label: `${desktop.t("theme.light")} / ${desktop.t("theme.dark")} / ${desktop.t("theme.system")}`, run: cycleTheme },
    { id: "lang", label: desktop.isZh() ? "Switch to English" : "切换为中文", run: toggleLanguage },
  ])

  onMount(async () => {
    if (playWelcomeHero()) {
      const heroTimer = window.setTimeout(() => setPlayWelcomeHero(false), 650)
      onCleanup(() => window.clearTimeout(heroTimer))
    }
    if (props.initialProvidersOpen) {
      props.onConsumeInitialProvidersOpen?.()
    }
    setRecentWorkspaces(rememberWorkspace(props.workspace))
    const initialSessionId = props.initialSessionId
    const initialOpenPromise = initialSessionId
      ? open(
          {
            id: initialSessionId,
            title: "",
            updatedAt: Date.now(),
            pinned: false,
            archived: false,
            location: props.workspace,
          },
          { skipWorkspaceSync: true },
        )
      : undefined
    const list = await refreshSessions().catch((cause: unknown) => {
      fail(cause)
      return [] as EngineSessionSummary[]
    })
    void refreshProviderAndModelCatalog()
    void refreshAcpAgents()
    void refreshUsageMetrics(undefined)
    void refreshWorkspaceCrons()
    // Quietly run incremental sync for opted-in external tools on startup (never runs if none enabled)
    void reader
      .externalSyncStatus(props.workspace)
      .then(async (status) => {
        if (!status.config.auto_sync_on_startup || status.config.enabled.length === 0) return
        const report = await reader.externalSyncRun({ workspace: props.workspace })
        if (report.synced_sessions > 0) void refreshSessions().catch(() => {})
      })
      .catch(() => {})
    if (initialOpenPromise) {
      await initialOpenPromise
      if (selected() === initialSessionId && !list.some((item) => item.id === initialSessionId) && events().length === 0 && !state()) {
        closeSelected()
      }
    }
    try {
      const initialTier = parseGuardrailTier(localStorage.getItem("miao.desktop.accessTier"))
      void selectGuardrailTier(initialTier, { forceSync: true })
    } catch {
      void selectGuardrailTier("ask", { forceSync: true })
    }
  })

  const syncSessionsOnVisible = () => {
    if (document.visibilityState !== "visible") return
    void refreshSessions().catch(() => {})
  }

  const activityTimer = window.setInterval(() => {
    if (document.visibilityState !== "visible") return
    void refreshSessions().catch(() => {})
    if (!view().running && !sessions().some((item) => item.activeRun)) return
    const sid = selected()
    if (sid && inspectorOpen() && inspectorTab() === "activity") {
      void reader.jobs(sid).then(setJobsData).catch(() => {})
    }
  }, 3000)

  window.addEventListener("focus", syncSessionsOnVisible)
  document.addEventListener("visibilitychange", syncSessionsOnVisible)

  onCleanup(() => {
    stopAcpPolling()
    transcriptResizeObserver?.disconnect()
    window.clearInterval(activityTimer)
    window.removeEventListener("focus", syncSessionsOnVisible)
    document.removeEventListener("visibilitychange", syncSessionsOnVisible)
    detach?.()
    detachProgress?.()
    void reader.close()
  })

  const welcome = () =>
    !activeAcpSession() &&
    shouldShowWelcome({
      selected: selected(),
      loadingSession: loadingSession(),
      switchingWorkspace: props.switchingWorkspace,
      timelineLength: view().timeline.length,
      running: view().running,
      hasStreaming: Boolean(streamingText() || streamingThinking()),
      hasPending: view().pendingApprovals.length > 0 || view().pendingQuestions.length > 0,
    })

  const hasComposerPayload = () => draft().trim().length > 0 || attached().length > 0 || mentions().length > 0
  const sendDisabled = () => !hasComposerPayload() || busy()
  const dirtyCount = () => vcsStatus()?.files?.length ?? 0
  const latestTurnEditedPaths = createMemo(() => {
    const items = view().timeline
    const edited = new Set<string>()
    for (let i = items.length - 1; i >= 0; i -= 1) {
      const item = items[i]
      if (item.kind === "user") break
      if (item.kind !== "toolGroup") continue
      for (const call of item.calls) {
        if (call.kind === "edit" && call.resource) edited.add(call.resource)
      }
    }
    return edited
  })
  const todoCount = () => countOpenTodos(extractSessionTodos(sessionStateDoc()))
  const workspaceTitle = () => basenameOf(props.workspace) || desktop.t("workspace.default")

  const statusPill = () => {
    const current = view().status
    if (current === "approval") return { label: desktop.t("status.approval"), cls: "miao-accent-pill" }
    if (current === "question") return { label: desktop.t("status.question"), cls: "miao-accent-pill" }
    if (current === "running") return { label: desktop.t("status.running"), cls: "miao-accent-pill" }
    if (current === "failed") return { label: desktop.t("status.failed"), cls: "miao-rust-pill" }
    return { label: live() ? desktop.t("status.live") : desktop.t("status.idle"), cls: "bg-v2-background-bg-layer-01 text-v2-text-text-muted" }
  }

  createEffect(() => {
    const active = view().running || busy()
    if (!active) {
      setActivityStartedAt(undefined)
      return
    }
    if (!activityStartedAt()) {
      const now = Date.now()
      setActivityStartedAt(now)
      setActivityNow(now)
    }
    const timer = window.setInterval(() => setActivityNow(Date.now()), 1000)
    onCleanup(() => window.clearInterval(timer))
  })

  const liveActivityBanner = createMemo(() => {
    const started = activityStartedAt()
    const elapsedSec = started ? Math.max(0, Math.floor((activityNow() - started) / 1000)) : 0
    return deriveLiveActivityBanner({
      running: view().running,
      submitting: busy(),
      activeTools: view().activeTools,
      retryNotice: view().retryNotice,
      livePhase: livePhase(),
      liveToolName: liveToolName(),
      liveToolArgBytes: liveToolArgBytes(),
      liveToolOutputLine: liveToolOutputLine(),
      streamingText: streamingText(),
      streamingThinking: streamingThinking(),
      elapsedSec,
      isZh: desktop.isZh(),
    })
  })

  const handleInspectPath = (path: string) => {
    setInspectorOpen(true)
    setInspectorTab("changes")
    setSelectedDiffPath(path)
    const sessionID = selected()
    if (sessionID) void loadDiff(sessionID, path)
  }

  return (
    <div
      class="flex h-dvh flex-col bg-v2-background-bg-deep text-v2-text-text-base select-none"
      onKeyDown={(event) => {
        const mod = event.metaKey || event.ctrlKey
        if (mod && event.key.toLowerCase() === "k") {
          event.preventDefault()
          setPaletteOpen((v) => !v)
        } else if (mod && event.key.toLowerCase() === "n") {
          event.preventDefault()
          startNewDraft()
        } else if (mod && event.key.toLowerCase() === "b") {
          event.preventDefault()
          setSidebarOpen((v) => !v)
        } else if (mod && event.key.toLowerCase() === "j") {
          event.preventDefault()
          setInspectorOpen((v) => !v)
        } else if (mod && event.key === "`") {
          event.preventDefault()
          setTerminalDrawerOpen((v) => !v)
        } else if (mod && event.key.toLowerCase() === "f" && selected()) {
          event.preventDefault()
          setThreadSearchOpen(true)
          queueMicrotask(() => {
            threadSearchInput?.focus()
            threadSearchInput?.select()
          })
        } else if (mod && event.key === ",") {
          event.preventDefault()
          setSettingsTab("general")
          setSettingsOpen((v) => !v)
        }
      }}
    >
      {/* Top Studio Header Bar (Windows decorum & macOS traffic-light aware) */}
      <header
        class={`flex h-12 shrink-0 items-center justify-between gap-2 border-b border-v2-border-border-muted/60 bg-v2-background-bg-base/95 px-3.5 backdrop-blur-sm ${isMac ? "pl-20" : ""} ${isWindows ? "pr-36" : ""}`}
        data-tauri-drag-region
      >
        {/* Left: Sidebar toggle + Workspace switcher + Git branch */}
        <div
          class="relative z-10 flex min-w-0 items-center gap-1"
          onMouseDown={(event) => event.stopPropagation()}
        >
          <button
            type="button"
            class="miao-press inline-flex size-8 items-center justify-center rounded-lg text-v2-text-text-muted hover:bg-v2-background-bg-layer-01 hover:text-v2-text-text-base"
            classList={{ "text-v2-text-text-base": sidebarOpen() }}
            title="Toggle Sidebar (Ctrl+B)"
            onClick={() => setSidebarOpen((v) => !v)}
          >
            <SidebarLeftIcon class="size-4" />
          </button>

          <div ref={workspaceMenuRef} class="relative">
            <button
              type="button"
              class="miao-press inline-flex h-8 max-w-[230px] items-center gap-1.5 rounded-lg px-2.5 text-12-medium text-v2-text-text-base hover:bg-v2-background-bg-layer-01 disabled:opacity-60"
              title={props.workspace}
              disabled={props.switchingWorkspace}
              aria-expanded={workspaceMenuOpen()}
              aria-haspopup="menu"
              onClick={() => {
                const next = !workspaceMenuOpen()
                setWorkspaceMenuOpen(next)
                if (next) void refreshWorktrees()
              }}
            >
              <FolderIcon class="size-3.5 shrink-0 text-v2-text-text-muted" />
              <span class="truncate">
                {props.switchingWorkspace ? desktop.t("workspace.switching") : workspaceTitle()}
              </span>
              <ChevronDownIcon class="size-3 shrink-0 text-v2-text-text-faint" />
            </button>

            <Show when={workspaceMenuOpen()}>
              <div
                role="menu"
                class="miao-menu-enter miao-modal-card absolute left-0 top-full z-50 mt-1.5 w-72 overflow-hidden rounded-2xl border border-v2-border-border-muted bg-v2-background-bg-base p-1.5"
              >
                <Show when={props.workspace}>
                  {(dir) => (
                    <div
                      class="mb-1 border-b border-v2-border-border-muted px-2.5 py-1.5 font-mono text-[10px] text-v2-text-text-faint break-all"
                      title={dir()}
                    >
                      {dir()}
                    </div>
                  )}
                </Show>
                <button
                  type="button"
                  role="menuitem"
                  class="flex w-full items-center gap-2 rounded-lg px-2.5 py-2 text-left text-12-medium text-v2-text-text-base transition-colors hover:bg-v2-background-bg-layer-01"
                  onClick={() => {
                    setWorkspaceMenuOpen(false)
                    props.onPickWorkspace(view().running ? undefined : selected())
                  }}
                >
                  <FolderIcon class="size-3.5 shrink-0 text-v2-text-text-muted" />
                  <span>{desktop.t("workspace.open")}</span>
                </button>
                <Show when={props.workspace}>
                  {(dir) => (
                    <button
                      type="button"
                      role="menuitem"
                      class="flex w-full items-center gap-2 rounded-lg px-2.5 py-1.5 text-left text-12-regular text-v2-text-text-muted transition-colors hover:bg-v2-background-bg-layer-01 hover:text-v2-text-text-base"
                      onClick={() => {
                        setWorkspaceMenuOpen(false)
                        props.onOpenPath(dir())
                      }}
                    >
                      <span class="truncate">{desktop.t("workspace.openInExplorer")}</span>
                    </button>
                  )}
                </Show>
                <button
                  type="button"
                  role="menuitem"
                  class="flex w-full items-center gap-2 rounded-lg px-2.5 py-1.5 text-left text-12-regular text-v2-text-text-muted transition-colors hover:bg-v2-background-bg-layer-01 hover:text-v2-text-text-base"
                  onClick={() => {
                    setWorkspaceMenuOpen(false)
                    props.onSelectWorkspace(undefined, view().running ? undefined : selected())
                  }}
                >
                  <span class="truncate">{desktop.t("workspace.default")}</span>
                </button>
                <Show when={vcsStatus()?.repository || worktrees().length > 0}>
                  <div class="my-1 border-t border-v2-border-border-muted" />
                  <div class="flex items-center justify-between px-2.5 py-1">
                    <span class="inline-flex items-center gap-1.5 text-[10px] font-medium uppercase tracking-wide text-v2-text-text-faint">
                      <GitBranchIcon class="size-3 miao-accent-text" />
                      <span>{desktop.t("worktree.section")}</span>
                    </span>
                  </div>
                  <div class="max-h-40 overflow-y-auto">
                    <For each={worktrees()}>
                      {(tree) => {
                        const isCurrent = () => sameWorkspacePath(tree.path, props.workspace)
                        return (
                          <div
                            class="group flex items-center justify-between gap-1.5 rounded-lg px-2.5 py-1.5 transition-colors hover:bg-v2-background-bg-layer-01"
                            classList={{ "bg-v2-background-bg-layer-01": isCurrent() }}
                          >
                            <button
                              type="button"
                              role="menuitem"
                              class="min-w-0 flex-1 text-left"
                              onClick={() => {
                                setWorkspaceMenuOpen(false)
                                if (!isCurrent()) props.onSelectWorkspace(tree.path, view().running ? undefined : selected())
                              }}
                            >
                              <div class="flex items-center gap-1.5">
                                <span class="truncate text-12-medium text-v2-text-text-base">{tree.branch || tree.name}</span>
                                <Show when={tree.main}>
                                  <span class="shrink-0 rounded bg-v2-background-bg-layer-02 px-1 py-0.5 text-[10px] text-v2-text-text-muted">
                                    {desktop.t("worktree.main")}
                                  </span>
                                </Show>
                              </div>
                              <div class="truncate font-mono text-[10px] text-v2-text-text-faint">{tree.name}</div>
                            </button>
                            <Show when={isCurrent()}>
                              <CheckCircleIcon class="size-3.5 shrink-0 miao-accent-text" />
                            </Show>
                            <Show when={!tree.main && !isCurrent()}>
                              <button
                                type="button"
                                class="inline-flex size-5 shrink-0 items-center justify-center rounded text-v2-text-text-faint opacity-0 transition-opacity hover:bg-v2-background-bg-layer-02 hover:text-v2-text-text-base group-hover:opacity-100"
                                title={desktop.t("worktree.remove")}
                                disabled={worktreeBusy()}
                                onClick={(event) => {
                                  event.stopPropagation()
                                  void removeWorktreeByName(tree.name)
                                }}
                              >
                                <TrashIcon class="size-3" />
                              </button>
                            </Show>
                          </div>
                        )
                      }}
                    </For>
                  </div>
                  <form
                    class="mt-1 flex items-center gap-1 px-1.5 pb-1"
                    onSubmit={(event) => {
                      event.preventDefault()
                      void createAndSwitchWorktree()
                    }}
                  >
                    <input
                      type="text"
                      class="min-w-0 flex-1 rounded-lg border border-v2-border-border-muted bg-v2-background-bg-deep px-2 py-1 text-[11px] outline-none placeholder:text-v2-text-text-faint focus:border-v2-border-border-strong"
                      placeholder={desktop.t("worktree.placeholder")}
                      value={worktreeDraft()}
                      disabled={worktreeBusy()}
                      onInput={(event) => setWorktreeDraft(event.currentTarget.value)}
                    />
                    <button
                      type="submit"
                      disabled={worktreeBusy() || !normalizeWorktreeName(worktreeDraft())}
                      class="miao-press shrink-0 rounded-lg miao-accent-bg px-2 py-1 text-[11px] font-medium text-white hover:opacity-90 disabled:opacity-35"
                    >
                      {worktreeBusy() ? desktop.t("worktree.creating") : desktop.t("worktree.new")}
                    </button>
                  </form>
                  <Show when={worktreeError()}>
                    {(msg) => (
                      <div class="mx-1.5 mb-1 rounded-lg miao-rust-surface border px-2 py-1 text-[10.5px]">
                        {msg()}
                      </div>
                    )}
                  </Show>
                </Show>

                <Show when={recentWorkspaces().length > 0}>
                  <div class="my-1 border-t border-v2-border-border-muted" />
                  <div class="px-2.5 py-1 text-[10px] font-medium uppercase tracking-wide text-v2-text-text-faint">
                    {desktop.t("workspace.recent")}
                  </div>
                  <div class="max-h-48 overflow-y-auto">
                    <For each={recentWorkspaces()}>
                      {(dir) => {
                        const isCurrent = () => sameWorkspacePath(dir, props.workspace)
                        return (
                          <button
                            type="button"
                            role="menuitem"
                            class="flex w-full items-center justify-between gap-2 rounded-lg px-2.5 py-1.5 text-left transition-colors hover:bg-v2-background-bg-layer-01"
                            classList={{ "bg-v2-background-bg-layer-01": isCurrent() }}
                            onClick={() => {
                              setWorkspaceMenuOpen(false)
                              if (!isCurrent()) props.onSelectWorkspace(dir, view().running ? undefined : selected())
                            }}
                          >
                            <div class="min-w-0 flex-1">
                              <div class="truncate text-12-medium text-v2-text-text-base">{basenameOf(dir)}</div>
                              <div class="truncate font-mono text-[10px] text-v2-text-text-faint">{dir}</div>
                            </div>
                            <Show when={isCurrent()}>
                              <CheckCircleIcon class="size-3.5 shrink-0 miao-accent-text" />
                            </Show>
                          </button>
                        )
                      }}
                    </For>
                  </div>
                </Show>
              </div>
            </Show>
          </div>

          <Show when={vcsStatus()?.repository}>
            <button
              type="button"
              class="hidden h-7 items-center gap-1.5 rounded-md px-2 text-11-medium text-v2-text-text-faint transition-colors hover:bg-v2-background-bg-layer-01 hover:text-v2-text-text-base sm:inline-flex"
              onClick={() => {
                setInspectorOpen(true)
                setInspectorTab("changes")
                void refreshVcs()
              }}
            >
              <GitBranchIcon class="size-3 shrink-0" />
              <span class="max-w-[120px] truncate">{vcsStatus()?.branch ?? "HEAD"}</span>
              <Show when={dirtyCount() > 0}>
                <span class="miao-accent-pill rounded-full px-1.5 text-[10px] font-semibold">
                  {dirtyCount()}
                </span>
              </Show>
            </button>
          </Show>
        </div>

        {/* Center: Active session title + live status pill (draggable) */}
        <div class="flex min-w-0 flex-1 items-center justify-center gap-2 px-2" data-tauri-drag-region>
          <Show when={state()}>
            {(current) => (
              <button
                type="button"
                class="min-w-0 max-w-md truncate rounded px-1.5 py-0.5 text-12-medium text-v2-text-text-base hover:bg-v2-background-bg-layer-01"
                onClick={() => {
                  const found = sessions().find((item) => item.id === current().id)
                  if (found) setDialog({ kind: "rename", session: found, title: displayTitle(found.title, found.preview) })
                }}
              >
                {displayTitle(current().title, sessions().find((item) => item.id === current().id)?.preview)}
              </button>
            )}
          </Show>
          <Show when={selected() && view().status !== "idle"}>
            <span class={`inline-flex shrink-0 items-center gap-1 rounded-full px-2 py-0.5 text-10-medium ${statusPill().cls}`}>
              <Show when={view().running}>
                <span class="size-1.5 animate-pulse rounded-full bg-current" />
              </Show>
              {statusPill().label}
            </span>
          </Show>
        </div>

        {/* Right: Quiet utility icons (Theme, Language, Settings, Right Sidebar) */}
        <div
          class="relative z-10 flex shrink-0 items-center gap-1"
          onMouseDown={(event) => event.stopPropagation()}
        >
          <button
            type="button"
            class="miao-press inline-flex size-8 items-center justify-center rounded-lg text-v2-text-text-muted hover:bg-v2-background-bg-layer-01 hover:text-v2-text-text-base"
            title={`${desktop.t("theme.light")} / ${desktop.t("theme.dark")} / ${desktop.t("theme.system")}`}
            onClick={cycleTheme}
          >
            <Show when={theme.colorScheme() === "light"}>
              <SunIcon class="size-3.5" />
            </Show>
            <Show when={theme.colorScheme() === "dark"}>
              <MoonIcon class="size-3.5" />
            </Show>
            <Show when={theme.colorScheme() === "system"}>
              <MonitorIcon class="size-3.5" />
            </Show>
          </button>

          <button
            type="button"
            class="miao-press inline-flex h-8 items-center justify-center gap-1 rounded-lg px-2 text-11-medium text-v2-text-text-muted hover:bg-v2-background-bg-layer-01 hover:text-v2-text-text-base"
            onClick={toggleLanguage}
          >
            <GlobeIcon class="size-3.5 shrink-0 opacity-80" />
            <span>{desktop.isZh() ? "EN" : "中"}</span>
          </button>

          <Show when={props.onSetRemoteControlEnabled}>
            <button
              type="button"
              disabled={remoteControlBusy()}
              class="miao-press inline-flex h-8 items-center justify-center gap-1.5 rounded-lg px-2 text-11-medium transition-colors disabled:opacity-50"
              classList={{
                "miao-accent-pill": Boolean(remoteControl()?.enabled),
                "text-v2-text-text-muted hover:bg-v2-background-bg-layer-01 hover:text-v2-text-text-base":
                  !remoteControl()?.enabled,
              }}
              title={
                remoteControl()?.enabled
                  ? desktop.t("remote.tooltipOn", {
                      host: remoteControl()?.host_name ?? "desktop",
                      hub: (remoteControl()?.hub_url ?? "https://hub.miao.biz").replace(/^https?:\/\//, ""),
                    })
                  : desktop.t("remote.tooltipOff")
              }
              onClick={() => void toggleRemoteControl()}
            >
              <span
                class="size-1.5 shrink-0 rounded-full"
                classList={{
                  "bg-emerald-500 animate-pulse": Boolean(remoteControl()?.enabled),
                  "bg-v2-text-text-faint/50": !remoteControl()?.enabled,
                }}
              />
              <span class="hidden lg:inline">
                {remoteControlBusy() ? desktop.t("remote.toggling") : desktop.t("remote.button")}
              </span>
            </button>
          </Show>

          <button
            type="button"
            class="miao-press inline-flex h-8 items-center justify-center gap-1.5 rounded-lg px-2 text-11-medium text-v2-text-text-muted hover:bg-v2-background-bg-layer-01 hover:text-v2-text-text-base"
            title={desktop.t("memory.title")}
            onClick={() => openMemoryModal("memory")}
          >
            <FileCodeIcon class="size-3.5 shrink-0 miao-accent-text opacity-90" />
            <span class="hidden lg:inline">{desktop.t("memory.button")}</span>
          </button>

          <button
            type="button"
            class="miao-press inline-flex h-8 items-center justify-center gap-1.5 rounded-lg px-2 text-11-medium text-v2-text-text-muted hover:bg-v2-background-bg-layer-01 hover:text-v2-text-text-base"
            classList={{ "miao-accent-pill": terminalDrawerOpen() }}
            title={`${desktop.t("ptyDrawer.title")} (Ctrl+\`)`}
            onClick={() => setTerminalDrawerOpen((v) => !v)}
          >
            <TerminalIcon class="size-3.5 shrink-0" />
            <span class="hidden lg:inline">{desktop.t("ptyDrawer.button")}</span>
          </button>

          <button
            type="button"
            class="miao-press inline-flex h-8 items-center justify-center gap-1.5 rounded-lg px-2 text-11-medium text-v2-text-text-muted hover:bg-v2-background-bg-layer-01 hover:text-v2-text-text-base"
            classList={{ "miao-accent-pill": browserPreviewOpen() }}
            title={desktop.t("browserPreview.title")}
            onClick={() => setBrowserPreviewOpen((v) => !v)}
          >
            <GlobeIcon class="size-3.5 shrink-0" />
            <span class="hidden lg:inline">{desktop.t("browserPreview.button")}</span>
          </button>

          <button
            type="button"
            class="miao-press inline-flex h-8 items-center justify-center gap-1.5 rounded-lg px-2 text-11-medium text-v2-text-text-muted hover:bg-v2-background-bg-layer-01 hover:text-v2-text-text-base"
            title={desktop.t("automations.title")}
            onClick={() => setAutomationsOpen(true)}
          >
            <ClockIcon class="size-3.5 shrink-0 miao-accent-text opacity-90" />
            <span class="hidden lg:inline">{desktop.t("automations.button")}</span>
            <Show when={enabledAutomationCount() > 0}>
              <span class="miao-accent-pill rounded-full px-1.5 py-0.5 font-mono text-[10px] leading-none">
                {enabledAutomationCount()}
              </span>
            </Show>
          </button>

          <div ref={ecosystemMenuRef} class="relative">
            <button
              type="button"
              class="miao-press inline-flex h-8 items-center justify-center gap-1.5 rounded-lg px-2 text-11-medium text-v2-text-text-muted hover:bg-v2-background-bg-layer-01 hover:text-v2-text-text-base"
              title={desktop.t("ecosystem.title")}
              onClick={() => setEcosystemMenuOpen((v) => !v)}
            >
              <LayersIcon class="size-3.5 shrink-0 opacity-85" />
              <span class="hidden lg:inline">{desktop.t("ecosystem.button")}</span>
            </button>
            <Show when={ecosystemMenuOpen()}>
              <div
                role="menu"
                class="miao-menu-enter miao-modal-card absolute right-0 top-full z-50 mt-1.5 w-72 overflow-hidden rounded-2xl border border-v2-border-border-muted bg-v2-background-bg-base p-1.5"
              >
                <div class="px-2.5 py-1 text-[10px] font-medium uppercase tracking-wide text-v2-text-text-faint">
                  {desktop.t("ecosystem.title")}
                </div>
                <button
                  type="button"
                  role="menuitem"
                  class="flex w-full items-start gap-2.5 rounded-xl px-2.5 py-2 text-left transition-colors hover:bg-v2-background-bg-layer-01"
                  onClick={() => {
                    setEcosystemMenuOpen(false)
                    void runShell(buildResumeInMttyCommand(props.workspace, selected()))
                  }}
                >
                  <TerminalIcon class="mt-0.5 size-3.5 shrink-0 miao-accent-text" />
                  <span class="min-w-0 flex-1">
                    <span class="block text-12-medium text-v2-text-text-base">
                      {selected() ? desktop.t("ecosystem.mttyResumeTitle") : desktop.t("ecosystem.mttyTitle")}
                    </span>
                    <span class="block truncate text-[10.5px] text-v2-text-text-faint">
                      {selected() ? desktop.t("ecosystem.mttyResumeDesc") : desktop.t("ecosystem.mttyDesc")}
                    </span>
                  </span>
                </button>
                <button
                  type="button"
                  role="menuitem"
                  class="flex w-full items-start gap-2.5 rounded-xl px-2.5 py-2 text-left transition-colors hover:bg-v2-background-bg-layer-01"
                  onClick={() => {
                    const cmd = buildResumeInCliCommand(selected())
                    void navigator.clipboard.writeText(cmd).then(() => {
                      setCopiedCliCmd(true)
                      setTimeout(() => setCopiedCliCmd(false), 1600)
                    })
                  }}
                >
                  <CommandIcon class="mt-0.5 size-3.5 shrink-0 text-v2-text-text-muted" />
                  <span class="min-w-0 flex-1">
                    <span class="block text-12-medium text-v2-text-text-base">
                      {copiedCliCmd() ? desktop.t("ecosystem.cliCopied") : desktop.t("ecosystem.cliCopyTitle")}
                    </span>
                    <span class="block truncate font-mono text-[10.5px] text-v2-text-text-faint">
                      {buildResumeInCliCommand(selected())}
                    </span>
                  </span>
                </button>
                <button
                  type="button"
                  role="menuitem"
                  disabled={remoteControlBusy()}
                  class="flex w-full items-start gap-2.5 rounded-xl px-2.5 py-2 text-left transition-colors hover:bg-v2-background-bg-layer-01 disabled:opacity-50"
                  onClick={() => {
                    setEcosystemMenuOpen(false)
                    if (props.onSetRemoteControlEnabled) {
                      void toggleRemoteControl()
                    } else {
                      props.onOpenExternal("https://miao.biz/zh/remote/")
                    }
                  }}
                >
                  <GlobeIcon class="mt-0.5 size-3.5 shrink-0 text-v2-text-text-muted" />
                  <span class="min-w-0 flex-1">
                    <span class="flex items-center justify-between gap-2 text-12-medium text-v2-text-text-base">
                      <span>{desktop.t("ecosystem.remoteTitle")}</span>
                      <span
                        class="inline-flex items-center gap-1 rounded-full px-1.5 py-0.5 text-[10px] font-medium"
                        classList={{
                          "miao-accent-pill": Boolean(remoteControl()?.enabled),
                          "bg-v2-background-bg-layer-02 text-v2-text-text-faint": !remoteControl()?.enabled,
                        }}
                      >
                        <span
                          class="size-1.5 rounded-full"
                          classList={{
                            "bg-emerald-500": Boolean(remoteControl()?.enabled),
                            "bg-v2-text-text-faint/60": !remoteControl()?.enabled,
                          }}
                        />
                        {remoteControl()?.enabled ? desktop.t("remote.on") : desktop.t("remote.off")}
                      </span>
                    </span>
                    <span class="block text-[10.5px] text-v2-text-text-faint">{desktop.t("ecosystem.remoteDesc")}</span>
                  </span>
                </button>
                <button
                  type="button"
                  role="menuitem"
                  class="flex w-full items-start gap-2.5 rounded-xl px-2.5 py-2 text-left transition-colors hover:bg-v2-background-bg-layer-01"
                  onClick={() => {
                    setEcosystemMenuOpen(false)
                    setHandoffModalOpen(true)
                  }}
                >
                  <SparklesIcon class="mt-0.5 size-3.5 shrink-0 miao-accent-text" />
                  <span class="min-w-0 flex-1">
                    <span class="block text-12-medium text-v2-text-text-base">{desktop.t("handoff.menuTitle")}</span>
                    <span class="block text-[10.5px] text-v2-text-text-faint">{desktop.t("handoff.menuDesc")}</span>
                  </span>
                </button>
                <button
                  type="button"
                  role="menuitem"
                  class="flex w-full items-start gap-2.5 rounded-xl px-2.5 py-2 text-left transition-colors hover:bg-v2-background-bg-layer-01"
                  onClick={() => {
                    setEcosystemMenuOpen(false)
                    props.onOpenExternal("https://miao.biz/zh/account/topup/")
                  }}
                >
                  <ArrowUpRightIcon class="mt-0.5 size-3.5 shrink-0 text-v2-text-text-muted" />
                  <span class="min-w-0 flex-1">
                    <span class="block text-12-medium text-v2-text-text-base">{desktop.t("ecosystem.walletTitle")}</span>
                    <span class="block text-[10.5px] text-v2-text-text-faint">{desktop.t("ecosystem.walletDesc")}</span>
                  </span>
                </button>
                <button
                  type="button"
                  role="menuitem"
                  class="flex w-full items-start gap-2.5 rounded-xl px-2.5 py-2 text-left transition-colors hover:bg-v2-background-bg-layer-01"
                  onClick={() => {
                    setEcosystemMenuOpen(false)
                    setSettingsTab("sync")
                    setSettingsOpen(true)
                  }}
                >
                  <HistoryIcon class="mt-0.5 size-3.5 shrink-0 miao-accent-text" />
                  <span class="min-w-0 flex-1">
                    <span class="block text-12-medium text-v2-text-text-base">{desktop.t("ecosystem.syncTitle")}</span>
                    <span class="block text-[10.5px] text-v2-text-text-faint">{desktop.t("ecosystem.syncDesc")}</span>
                  </span>
                </button>
                <div class="my-1 border-t border-v2-border-border-muted" />
                <button
                  type="button"
                  role="menuitem"
                  class="flex w-full items-center justify-between rounded-xl px-2.5 py-1.5 text-left text-11-medium text-v2-text-text-muted transition-colors hover:bg-v2-background-bg-layer-01 hover:text-v2-text-text-base"
                  onClick={() => setNotifyEnabled(!notifyEnabled())}
                >
                  <span>{notifyEnabled() ? desktop.t("notify.enabled") : desktop.t("notify.disabled")}</span>
                  <span
                    class="size-2 rounded-full"
                    classList={{
                      "miao-accent-bg": notifyEnabled(),
                      "bg-v2-border-border-strong": !notifyEnabled(),
                    }}
                  />
                </button>
              </div>
            </Show>
          </div>

          <button
            type="button"
            class="miao-press relative inline-flex h-8 items-center justify-center gap-1.5 rounded-lg px-2 text-11-medium text-v2-text-text-muted hover:bg-v2-background-bg-layer-01 hover:text-v2-text-text-base"
            title={`${desktop.t("wallet.cardTitle")} · ${pricingWindow().tooltip}`}
            onClick={() => {
              setInspectorTab("usage")
              setInspectorOpen(true)
              void refreshMiaoWallet(false)
            }}
          >
            <WalletIcon class="size-3.5 shrink-0 miao-accent-text" />
            <Show
              when={miaoWallet()?.connected ? miaoWallet() : undefined}
              fallback={<span class="hidden md:inline">{desktop.t("wallet.headerLogin")}</span>}
            >
              {(wallet) => (
                <span class="hidden font-mono text-[11px] text-v2-text-text-base md:inline">
                  {summarizeMiaoWallet(wallet(), desktop.isZh()).pillText}
                </span>
              )}
            </Show>
            <span
              class="inline-flex items-center gap-1 rounded-full px-1.5 py-0.5 text-[10px] font-semibold leading-none"
              style={{
                background: pricingWindow().isPeak ? "rgba(217, 119, 6, 0.14)" : "rgba(16, 185, 129, 0.14)",
                color: pricingWindow().isPeak ? "#d97706" : "#059669",
              }}
              title={pricingWindow().tooltip}
            >
              <span
                class="inline-block rounded-full"
                style={{
                  width: "5px",
                  height: "5px",
                  background: pricingWindow().isPeak ? "#f59e0b" : "#10b981",
                }}
              />
              {pricingWindow().shortLabel}
            </span>
          </button>

          <button
            type="button"
            class="miao-press relative inline-flex h-8 items-center justify-center gap-1.5 rounded-lg px-2 text-11-medium text-v2-text-text-muted hover:bg-v2-background-bg-layer-01 hover:text-v2-text-text-base"
            title={desktop.t("providers.title")}
            onClick={() => setProvidersOpen(true)}
          >
            <KeyIcon class="size-3.5 shrink-0 miao-accent-text" />
            <span class="hidden md:inline">{desktop.t("providers.headerButton")}</span>
            <Show when={catalog().length === 0}>
              <span class="size-1.5 rounded-full miao-accent-bg" />
            </Show>
          </button>

          <button
            type="button"
            class="miao-press inline-flex size-8 items-center justify-center rounded-lg text-v2-text-text-muted hover:bg-v2-background-bg-layer-01 hover:text-v2-text-text-base"
            title={`${desktop.t("settings.title")} (Ctrl+,)`}
            onClick={() => {
              setSettingsTab("general")
              setSettingsOpen(true)
            }}
          >
            <SettingsIcon class="size-3.5" />
          </button>

          <button
            type="button"
            class="miao-press inline-flex h-8 items-center gap-1.5 rounded-lg px-2 text-11-medium"
            classList={{
              "bg-v2-background-bg-layer-01 text-v2-text-text-base": inspectorOpen(),
              "text-v2-text-text-muted hover:bg-v2-background-bg-layer-01 hover:text-v2-text-text-base": !inspectorOpen(),
            }}
            title={`${desktop.t("inspector.toggle")} (Ctrl+J)`}
            onClick={() => setInspectorOpen((v) => !v)}
          >
            <SidebarRightIcon class="size-4" />
            <Show when={dirtyCount() + todoCount() > 0}>
              <span class="miao-accent-pill rounded-full px-1.5 text-[10px] font-medium">
                {dirtyCount() + todoCount()}
              </span>
            </Show>
          </button>
        </div>
      </header>

      <Show when={props.workspaceError}>
        {(message) => (
          <div class="miao-rust-surface flex items-center justify-between gap-2 border-b px-4 py-1.5 text-11-regular">
            <span class="truncate">{message()}</span>
            <button
              type="button"
              class="shrink-0 text-11-medium underline hover:opacity-80"
              onClick={() => props.onClearWorkspaceError?.()}
            >
              ×
            </button>
          </div>
        )}
      </Show>

      {/* Main Three-Pane Body */}
      <div class="flex min-h-0 flex-1 overflow-hidden">
        {/* Left Sidebar (smooth animated rail) */}
        <aside
          data-rail="left"
          data-open={sidebarOpen() ? "true" : "false"}
          aria-hidden={!sidebarOpen()}
          class="miao-rail miao-rail-left border-r border-v2-border-border-muted/60 bg-v2-background-bg-deep"
        >
          <div class="miao-rail-inner flex w-[256px] flex-col">
            <div class="flex flex-col gap-2.5 px-3.5 pb-2.5 pt-3.5">
              <div class="flex items-center justify-between gap-2">
                <div class="flex items-center gap-2">
                  <MiaoCatIcon class="size-6 shrink-0" />
                  <span class="text-14-medium tracking-tight text-v2-text-text-base">miao</span>
                </div>
                <button
                  type="button"
                  class="miao-press inline-flex h-7 items-center gap-1 rounded-lg border border-v2-border-border-muted/80 bg-v2-background-bg-base px-2.5 text-11-medium text-v2-text-text-base hover:border-v2-border-border-strong"
                  title={`${desktop.t("sidebar.newTask")} (Ctrl+N)`}
                  onClick={() => startNewDraft()}
                >
                  <Icon name="plus" size="small" />
                  <span>{desktop.t("sidebar.newTask")}</span>
                </button>
              </div>

              <Show when={visibleSessions().length > 0}>
                <div class="relative">
                  <span class="absolute left-2.5 top-1/2 -translate-y-1/2 text-v2-icon-icon-muted">
                    <Icon name="magnifying-glass" size="small" />
                  </span>
                  <input
                    ref={(el) => {
                      sidebarSearchInput = el
                    }}
                    type="search"
                    class="w-full rounded-xl border border-v2-border-border-muted/60 bg-v2-background-bg-base/75 py-1.5 pl-8 pr-2.5 text-12-regular outline-none transition-colors placeholder:text-v2-text-text-faint focus:border-v2-border-border-strong focus:bg-v2-background-bg-base"
                    placeholder={language.t("desktop.surface.sidebar.search")}
                    value={query()}
                    onInput={(event) => setQuery(event.currentTarget.value)}
                  />
                </div>
              </Show>

              <div class="flex items-center justify-between gap-1.5">
                <div class="inline-flex items-center rounded-lg border border-v2-border-border-muted/60 bg-v2-background-bg-base/60 p-0.5 text-[11px]">
                  <button
                    type="button"
                    class="miao-press inline-flex items-center gap-1 rounded-md px-2 py-0.5 font-medium"
                    classList={{
                      "bg-v2-background-bg-base text-v2-text-text-base shadow-xs": groupState().mode === "custom",
                      "text-v2-text-text-faint hover:text-v2-text-text-base": groupState().mode !== "custom",
                    }}
                    onClick={() => setGroupMode("custom")}
                  >
                    <LayersIcon class="size-3 shrink-0 opacity-80" />
                    <span>{desktop.t("sidebar.modeCustom")}</span>
                  </button>
                  <button
                    type="button"
                    class="miao-press inline-flex items-center gap-1 rounded-md px-2 py-0.5 font-medium"
                    classList={{
                      "bg-v2-background-bg-base text-v2-text-text-base shadow-xs": groupState().mode === "folder",
                      "text-v2-text-text-faint hover:text-v2-text-text-base": groupState().mode !== "folder",
                    }}
                    onClick={() => setGroupMode("folder")}
                  >
                    <FolderIcon class="size-3 shrink-0 opacity-80" />
                    <span>{desktop.t("sidebar.modeFolder")}</span>
                  </button>
                </div>
                <Show when={groupState().mode === "custom"}>
                  <button
                    type="button"
                    class="miao-press inline-flex h-6 items-center gap-1 rounded-md px-1.5 text-[11px] font-medium text-v2-text-text-faint hover:bg-v2-background-bg-layer-01 hover:text-v2-text-text-base"
                    title={desktop.t("sidebar.newGroup")}
                    onClick={() => setGroupDialog({ kind: "create", name: "", color: "vermilion" })}
                  >
                    <Icon name="plus" size="small" />
                    <span>{desktop.t("sidebar.newGroup")}</span>
                  </button>
                </Show>
              </div>

              <Show when={visibleSessions().some((item) => item.pinned || item.archived)}>
                <div class="flex items-center gap-1 text-11-medium">
                  {(["all", "pinned", "archived"] as const).map((tab) => (
                    <button
                      type="button"
                      class="miao-press rounded-lg px-2.5 py-1"
                      classList={{
                        "bg-v2-background-bg-base text-v2-text-text-base shadow-xs": sidebarFilter() === tab,
                        "text-v2-text-text-faint hover:text-v2-text-text-base": sidebarFilter() !== tab,
                      }}
                      onClick={() => setSidebarFilter(tab)}
                    >
                      {desktop.t(`sidebar.${tab}`)}
                    </button>
                  ))}
                </div>
              </Show>
            </div>

            <div class="min-h-0 flex-1 overflow-y-auto px-2.5 pb-2">
              <Show
                when={needsYouItems().length > 0}
                fallback={
                  <div class="mb-2 flex items-center justify-between gap-2 rounded-xl border border-v2-border-border-muted/60 bg-v2-background-bg-base/60 px-2.5 py-1.5">
                    <div class="flex items-center gap-1.5">
                      <span class="size-1.5 rounded-full bg-emerald-500/75" />
                      <span class="text-[11px] font-medium text-v2-text-text-muted">
                        {desktop.t("needsYou.title")}
                      </span>
                    </div>
                    <span class="text-[10.5px] text-v2-text-text-faint">{desktop.t("needsYou.empty")}</span>
                  </div>
                }
              >
                <div class="mb-2 rounded-xl border miao-accent-border bg-v2-background-bg-base/85 p-2">
                  <div class="mb-1.5 flex items-center justify-between gap-1.5 px-1">
                    <div class="flex items-center gap-1.5">
                      <span class="size-2 rounded-full miao-accent-bg" />
                      <span class="text-[11px] font-semibold text-v2-text-text-base">
                        {desktop.t("needsYou.title")}
                      </span>
                      <span class="miao-accent-pill rounded-full px-1.5 py-0.5 font-mono text-[10px] leading-none">
                        {needsYouItems().length}
                      </span>
                    </div>
                    <Show when={finishedSessions().size > 0}>
                      <button
                        type="button"
                        class="text-[10.5px] text-v2-text-text-faint hover:text-v2-text-text-base"
                        onClick={() => setFinishedSessions(new Set<string>())}
                      >
                        {desktop.t("needsYou.markAllRead")}
                      </button>
                    </Show>
                  </div>
                  <div class="flex flex-col gap-1">
                    <For each={needsYouItems()}>
                      {(item) => (
                        <button
                          type="button"
                          class="miao-press flex w-full items-center justify-between gap-1.5 rounded-lg px-2 py-1.5 text-left transition-colors hover:bg-v2-background-bg-layer-01"
                          classList={{
                            "bg-v2-background-bg-layer-01": selected() === item.sessionId,
                          }}
                          onClick={() => {
                            setFinishedSessions((prev) => {
                              if (!prev.has(item.sessionId)) return prev
                              const next = new Set(prev)
                              next.delete(item.sessionId)
                              return next
                            })
                            void open(item.session)
                          }}
                        >
                          <span class="min-w-0 flex-1 truncate text-11-medium text-v2-text-text-base">
                            {item.title}
                          </span>
                          <span
                            class="shrink-0 rounded-full px-1.5 py-0.5 text-[10px] font-medium leading-none"
                            classList={{
                              "miao-accent-pill": item.kind === "approval" || item.kind === "question",
                              "miao-rust-pill": item.kind === "failed",
                              "bg-v2-background-bg-layer-02 text-v2-text-text-muted": item.kind === "finished",
                            }}
                          >
                            {desktop.t(`needsYou.${item.kind}`)}
                          </span>
                        </button>
                      )}
                    </For>
                  </div>
                </div>
              </Show>
              <Show when={acpSessions().length > 0}>
                <div class="mb-2 flex flex-col gap-1 border-b border-v2-border-border-muted/60 pb-2">
                  <div class="flex items-center justify-between px-2 py-0.5">
                    <span class="text-[10.5px] font-medium uppercase tracking-wide text-v2-text-text-faint">
                      {desktop.isZh() ? "外部 ACP 会话" : "External ACP"}
                    </span>
                    <span class="rounded-full bg-v2-background-bg-layer-01 px-1.5 py-0.5 font-mono text-[9.5px] text-v2-text-text-faint">
                      {acpSessions().length}
                    </span>
                  </div>
                  <For each={acpSessions()}>
                    {(item) => (
                      <div
                        class="group flex items-center gap-1 rounded-xl px-2 py-1.5 transition-colors hover:bg-v2-background-bg-layer-01/80"
                        classList={{
                          "bg-v2-background-bg-layer-01": activeAcpSessionId() === item.id,
                        }}
                      >
                        <button
                          type="button"
                          class="flex min-w-0 flex-1 flex-col text-left"
                          onClick={() => openAcpSession(item)}
                        >
                          <div class="flex items-center gap-1.5">
                            <span class="miao-accent-pill shrink-0 rounded px-1 py-0.5 font-mono text-[9px] leading-none">
                              {item.agentId}
                            </span>
                            <span class="min-w-0 flex-1 truncate text-12-medium text-v2-text-text-base">
                              {item.title}
                            </span>
                          </div>
                          <span class="mt-0.5 truncate text-[10px] text-v2-text-text-faint">
                            {item.agentLabel} · {item.turns.length} {desktop.isZh() ? "轮" : "turns"}
                          </span>
                        </button>
                        <button
                          type="button"
                          class="invisible shrink-0 rounded-md p-1 text-v2-text-text-faint hover:bg-v2-background-bg-layer-02 hover:text-v2-text-text-base group-hover:visible"
                          title={language.t("desktop.surface.action.delete")}
                          onClick={(event) => {
                            event.stopPropagation()
                            deleteAcpSession(item.id)
                          }}
                        >
                          <Icon name="xmark-small" size="small" />
                        </button>
                      </div>
                    )}
                  </For>
                </div>
              </Show>
              <For each={groups()}>
                {(group) => (
                  <Show when={group.rows.length > 0 || group.showWhenEmpty}>
                    <div
                      class="rounded-xl transition-colors"
                      classList={{
                        "bg-v2-background-bg-layer-01/80 ring-1 ring-v2-border-border-strong":
                          dropTargetKey() === group.key && Boolean(draggingSessionId()),
                      }}
                      onDragOver={(event) => {
                        if (!draggingSessionId()) return
                        if (group.customGroup || group.key === "today" || group.key === "earlier") {
                          event.preventDefault()
                          setDropTargetKey(group.key)
                        }
                      }}
                      onDragLeave={() => {
                        if (dropTargetKey() === group.key) setDropTargetKey(undefined)
                      }}
                      onDrop={(event) => {
                        const sid = draggingSessionId()
                        setDropTargetKey(undefined)
                        setDraggingSessionId(undefined)
                        if (!sid) return
                        event.preventDefault()
                        if (group.customGroup) {
                          updateGroupState((prev) => assignSessionToGroup(prev, sid, group.customGroup!.id))
                        } else if (group.key === "today" || group.key === "earlier") {
                          updateGroupState((prev) => assignSessionToGroup(prev, sid, undefined))
                        }
                      }}
                    >
                      <div class="group/sec flex items-center justify-between gap-1 px-2 pb-1 pt-2.5">
                        <button
                          type="button"
                          class="flex min-w-0 flex-1 items-center gap-1.5 text-left text-v2-text-text-faint hover:text-v2-text-text-base"
                          onClick={() => {
                            if (group.customGroup) {
                              updateGroupState((prev) => toggleGroupCollapsed(prev, group.customGroup!.id))
                            } else {
                              updateGroupState((prev) =>
                                toggleSectionCollapsed(prev, group.key, group.key === "external"),
                              )
                            }
                          }}
                        >
                          <Show
                            when={!group.collapsed}
                            fallback={<ChevronRightIcon class="size-3 shrink-0 opacity-70" />}
                          >
                            <ChevronDownIcon class="size-3 shrink-0 opacity-70" />
                          </Show>
                          <Show when={group.customGroup}>
                            {(custom) => (
                              <span
                                class="size-2 shrink-0 rounded-full"
                                style={{ background: groupColorDot(custom().color) }}
                              />
                            )}
                          </Show>
                          <Show when={group.folderPath !== undefined}>
                            <FolderIcon class="size-3 shrink-0 opacity-70" />
                          </Show>
                          <span class="miao-kicker truncate">{group.label}</span>
                          <span class="shrink-0 font-mono text-[10px] opacity-60">{group.rows.length}</span>
                        </button>
                        <Show when={group.customGroup}>
                          {(custom) => (
                            <div class="flex shrink-0 items-center gap-0.5 opacity-0 transition-opacity group-hover/sec:opacity-100">
                              <button
                                type="button"
                                class="inline-flex size-5 items-center justify-center rounded text-v2-text-text-faint hover:bg-v2-background-bg-layer-01 hover:text-v2-text-text-base"
                                title={desktop.t("sidebar.newTaskInGroup")}
                                onClick={() => startNewDraft(custom().id)}
                              >
                                <Icon name="plus" size="small" />
                              </button>
                              <button
                                type="button"
                                class="inline-flex size-5 items-center justify-center rounded text-[10px] text-v2-text-text-faint hover:bg-v2-background-bg-layer-01 hover:text-v2-text-text-base"
                                title={desktop.t("sidebar.renameGroup")}
                                onClick={() =>
                                  setGroupDialog({
                                    kind: "edit",
                                    group: custom(),
                                    name: custom().name,
                                    color: custom().color,
                                  })
                                }
                              >
                                ✎
                              </button>
                              <button
                                type="button"
                                class="inline-flex size-5 items-center justify-center rounded text-[11px] text-v2-text-text-faint hover:bg-v2-background-bg-layer-01 hover:text-v2-text-text-base"
                                title={desktop.t("sidebar.deleteGroup")}
                                onClick={() => {
                                  if (draftGroupId() === custom().id) setDraftGroupId(undefined)
                                  updateGroupState((prev) => deleteSessionGroup(prev, custom().id))
                                }}
                              >
                                ×
                              </button>
                            </div>
                          )}
                        </Show>
                      </div>

                      <Show when={!group.collapsed}>
                        <Show
                          when={group.rows.length > 0}
                          fallback={
                            <p class="px-3 pb-2 pt-0.5 text-[11px] text-v2-text-text-faint/70">
                              {desktop.t("sidebar.emptyGroupHint")}
                            </p>
                          }
                        >
                          <For each={group.rows}>
                            {(session) => {
                              const isSelected = () => session.id === selected()
                              const assignedGroupId = () => groupState().assignments[session.id]
                              const resolvedTitle = () => displayTitle(session.title, session.preview)
                              const distinctPreview = () => {
                                const text = session.preview?.replace(/\s+/g, " ").trim() ?? ""
                                return text && text !== resolvedTitle() ? text : ""
                              }
                              return (
                                <MenuV2.Context>
                                  <MenuV2.Context.Trigger as="div" class="contents">
                                    <button
                                      type="button"
                                      draggable={groupState().mode === "custom"}
                                      onDragStart={() => setDraggingSessionId(session.id)}
                                      onDragEnd={() => {
                                        setDraggingSessionId(undefined)
                                        setDropTargetKey(undefined)
                                      }}
                                      class="miao-press relative mb-0.5 flex w-full flex-col gap-0.5 overflow-hidden rounded-xl px-3 py-2 text-left hover:bg-v2-background-bg-layer-01/80"
                                      classList={{
                                        "bg-v2-background-bg-base shadow-xs": isSelected(),
                                        "opacity-50": draggingSessionId() === session.id,
                                      }}
                                      onClick={() => void open(session)}
                                    >
                                      <Show when={isSelected()}>
                                        <span class="miao-accent-bg absolute bottom-2 left-0 top-2 w-[2.5px] rounded-r-full" />
                                      </Show>
                                      <div class="flex w-full items-center justify-between gap-1.5">
                                        <span class="flex min-w-0 flex-1 items-center gap-1.5">
                                          <Show
                                            when={(isSelected() && view().running) || Boolean(session.activeRun)}
                                            fallback={
                                              <Show
                                                when={finishedSessions().has(session.id)}
                                                fallback={
                                                  <Show when={session.pinned}>
                                                    <PinIcon class="size-3 shrink-0 miao-accent-text" />
                                                  </Show>
                                                }
                                              >
                                                <span class="miao-accent-bg size-2 shrink-0 rounded-full" />
                                              </Show>
                                            }
                                          >
                                            <span class="miao-accent-bg size-2 shrink-0 animate-pulse rounded-full" />
                                          </Show>
                                          <span class="min-w-0 flex-1 truncate text-12-medium text-v2-text-text-base">
                                            {resolvedTitle()}
                                          </span>
                                        </span>
                                        <Show when={formatSessionTimestamp(session.updatedAt, language.t("desktop.surface.group.justNow"), desktop.isZh())}>
                                          {(stamp) => (
                                            <span class="shrink-0 font-mono text-[10px] text-v2-text-text-faint">
                                              {stamp()}
                                            </span>
                                          )}
                                        </Show>
                                      </div>
                                      <Show when={distinctPreview() || (session.location && groupState().mode !== "folder")}>
                                        <div class="flex items-center justify-between gap-2">
                                          <Show when={distinctPreview()}>
                                            <p class="min-w-0 flex-1 truncate text-11-regular text-v2-text-text-faint">{distinctPreview()}</p>
                                          </Show>
                                          <Show when={session.location && groupState().mode !== "folder"}>
                                            <span
                                              class="inline-flex max-w-[110px] shrink-0 items-center gap-1 truncate font-mono text-[10px] text-v2-text-text-faint/80"
                                              title={session.location}
                                            >
                                              <FolderIcon class="size-2.5 shrink-0 opacity-70" />
                                              <span class="truncate">{basenameOf(session.location)}</span>
                                            </span>
                                          </Show>
                                        </div>
                                      </Show>
                                    </button>
                                  </MenuV2.Context.Trigger>
                                  <MenuV2.Context.Portal>
                                    <MenuV2.Context.Content>
                                      <MenuV2.Item onSelect={() => void togglePin(session)}>
                                        {session.pinned ? language.t("desktop.surface.action.unpin") : language.t("desktop.surface.action.pin")}
                                      </MenuV2.Item>
                                      <MenuV2.Item onSelect={() => setDialog({ kind: "rename", session, title: displayTitle(session.title, session.preview) })}>
                                        {language.t("desktop.surface.action.rename")}
                                      </MenuV2.Item>
                                      <MenuV2.Item onSelect={() => void forkCurrentSession(session.id)}>
                                        {desktop.t("sidebar.fork")}
                                      </MenuV2.Item>
                                      <MenuV2.Item onSelect={() => void toggleArchive(session)}>
                                        {session.archived ? language.t("desktop.surface.action.restore") : language.t("desktop.surface.action.archive")}
                                      </MenuV2.Item>
                                      <MenuV2.Separator />
                                      <For each={groupState().groups}>
                                        {(custom) => (
                                          <MenuV2.Item
                                            onSelect={() =>
                                              updateGroupState((prev) =>
                                                assignSessionToGroup(
                                                  prev,
                                                  session.id,
                                                  assignedGroupId() === custom.id ? undefined : custom.id,
                                                ),
                                              )
                                            }
                                          >
                                            <span class="flex w-full items-center justify-between gap-2">
                                              <span class="flex items-center gap-1.5 truncate">
                                                <span
                                                  class="size-2 shrink-0 rounded-full"
                                                  style={{ background: groupColorDot(custom.color) }}
                                                />
                                                <span class="truncate">{custom.name}</span>
                                              </span>
                                              <Show when={assignedGroupId() === custom.id}>
                                                <span class="text-[10px] opacity-70">✓</span>
                                              </Show>
                                            </span>
                                          </MenuV2.Item>
                                        )}
                                      </For>
                                      <Show when={assignedGroupId()}>
                                        <MenuV2.Item
                                          onSelect={() =>
                                            updateGroupState((prev) => assignSessionToGroup(prev, session.id, undefined))
                                          }
                                        >
                                          {desktop.t("sidebar.removeFromGroup")}
                                        </MenuV2.Item>
                                      </Show>
                                      <MenuV2.Item
                                        onSelect={() =>
                                          setGroupDialog({
                                            kind: "create",
                                            name: "",
                                            color: "vermilion",
                                            assignSessionId: session.id,
                                          })
                                        }
                                      >
                                        {desktop.t("sidebar.newGroupAndMove")}
                                      </MenuV2.Item>
                                      <MenuV2.Separator />
                                      <MenuV2.Item
                                        class="miao-rust-text"
                                        onSelect={() => setDialog({ kind: "delete", session, title: displayTitle(session.title, session.preview) })}
                                      >
                                        {language.t("desktop.surface.action.delete")}
                                      </MenuV2.Item>
                                    </MenuV2.Context.Content>
                                  </MenuV2.Context.Portal>
                                </MenuV2.Context>
                              )
                            }}
                          </For>
                        </Show>
                      </Show>
                    </div>
                  </Show>
                )}
              </For>
              <Show when={groups().every((group) => group.rows.length === 0 && !group.showWhenEmpty)}>
                <p class="px-3 py-8 text-center text-11-regular text-v2-text-text-faint">
                  {query() ? language.t("desktop.surface.sidebar.noMatch") : language.t("desktop.surface.sidebar.empty")}
                </p>
              </Show>
            </div>

            <div class="flex items-center justify-between gap-2 border-t border-v2-border-border-muted/50 px-3.5 py-2.5">
              <span class="inline-flex min-w-0 items-center gap-1.5 font-mono text-[11px] text-v2-text-text-faint">
                <FolderIcon class="size-3 shrink-0 opacity-75" />
                <span class="truncate">{workspaceTitle()}</span>
              </span>
              <button
                type="button"
                class="miao-press inline-flex shrink-0 items-center gap-1 rounded-md border border-v2-border-border-muted/80 bg-v2-background-bg-base px-1.5 py-0.5 font-mono text-[11px] text-v2-text-text-faint hover:text-v2-text-text-base"
                onClick={() => setPaletteOpen(true)}
              >
                <CommandIcon class="size-2.5 shrink-0 opacity-75" />
                <span>Ctrl+K</span>
              </button>
            </div>
          </div>
        </aside>

        {/* Center Conversation Stage */}
        <main
          class="relative flex min-w-0 flex-1 flex-col bg-v2-background-bg-base select-text"
          onDragOver={(event) => {
            if (event.dataTransfer?.types.includes("Files")) {
              event.preventDefault()
              setDragOver(true)
            }
          }}
          onDragLeave={() => setDragOver(false)}
          onDrop={(event) => {
            event.preventDefault()
            setDragOver(false)
            if (event.dataTransfer?.files.length) void attach(event.dataTransfer.files)
          }}
        >
          <Show when={dragOver()}>
            <div class="pointer-events-none absolute inset-3 z-30 flex items-center justify-center rounded-2xl border-2 border-dashed miao-accent-border bg-v2-background-bg-base/90">
              <div class="text-14-medium text-v2-text-text-base">{desktop.t("composer.dropHint")}</div>
            </div>
          </Show>

          <input
            ref={fileInput}
            type="file"
            multiple
            class="hidden"
            onChange={(event) => {
              if (event.currentTarget.files?.length) void attach(event.currentTarget.files)
              event.currentTarget.value = ""
            }}
          />

          <Show
            when={!welcome()}
            fallback={
              <div class="flex min-h-0 flex-1 flex-col overflow-y-auto">
                <div class="mx-auto flex min-h-full w-full max-w-[680px] flex-col items-center justify-center px-6 py-14">
                  <div class={`flex flex-col items-center ${playWelcomeHero() ? "miao-hero-enter" : ""}`}>
                    <MiaoCatIcon class="mb-3.5 size-12" />
                    <h1 class="miao-display-title text-center text-[32px] text-v2-text-text-base sm:text-[36px]">
                      {desktop.t("composer.welcomeTitle")}
                    </h1>
                    <Show when={draftGroup()}>
                      {(group) => (
                        <div class="mt-2.5 inline-flex items-center gap-1.5 rounded-full border border-v2-border-border-muted/80 bg-v2-background-bg-layer-01/70 px-2.5 py-0.5 text-11-medium text-v2-text-text-muted">
                          <span
                            class="size-2 shrink-0 rounded-full"
                            style={{ background: groupColorDot(group().color) }}
                          />
                          <span>{group().name}</span>
                          <button
                            type="button"
                            class="ml-0.5 text-v2-text-text-faint hover:text-v2-text-text-base"
                            onClick={() => setDraftGroupId(undefined)}
                          >
                            ×
                          </button>
                        </div>
                      )}
                    </Show>
                  </div>

                  {/* Welcome Composer */}
                  <div class={`mt-8 w-full ${playWelcomeHero() ? "miao-hero-delay-1" : ""}`}>
                    <Show when={error()}>
                      {(message) => (
                        <div class="miao-rust-surface mb-3 flex flex-wrap items-center gap-2 rounded-xl border px-3 py-2 text-11-regular">
                          <span class="min-w-0 flex-1 break-words" role="alert">
                            {message()}
                          </span>
                          <Show when={isQuotaExhaustedMessage(message())}>
                            <div class="flex shrink-0 items-center gap-1.5">
                              <button
                                type="button"
                                class="miao-press rounded-lg border border-current/25 px-2 py-0.5 text-[10.5px] font-medium hover:bg-black/5"
                                onClick={() => setProvidersOpen(true)}
                              >
                                {desktop.t("wallet.switchAccount")}
                              </button>
                              <button
                                type="button"
                                class="miao-press rounded-lg miao-accent-bg px-2.5 py-0.5 text-[10.5px] font-medium text-white hover:opacity-90"
                                onClick={() =>
                                  props.onOpenExternal?.(
                                    miaoWallet()?.topup_url || "https://miao.biz/zh/account/topup/",
                                  )
                                }
                              >
                                {desktop.t("wallet.topupNow")}
                              </button>
                            </div>
                          </Show>
                          <button
                            type="button"
                            class="shrink-0 opacity-70 hover:opacity-100"
                            aria-label={language.t("desktop.surface.action.close")}
                            onClick={() => setError(undefined)}
                          >
                            <Icon name="xmark-small" size="small" />
                          </button>
                        </div>
                      )}
                    </Show>
                    <div class="miao-composer-shell relative flex w-full flex-col rounded-2xl border border-v2-border-border-muted/90 bg-v2-background-bg-base focus-within:border-v2-border-border-strong">
                    <Show when={mentionSuggestions().length > 0}>
                      <div class="miao-menu-enter miao-modal-card absolute bottom-full left-0 right-0 z-20 mb-2 max-h-60 overflow-y-auto rounded-2xl border border-v2-border-border-muted bg-v2-background-bg-base p-1.5">
                        <div class="px-2.5 py-1 text-[10px] font-medium uppercase tracking-wide text-v2-text-text-faint">
                          {desktop.t("composer.mentionTitle")}
                        </div>
                        <For each={mentionSuggestions()}>
                          {(item, idx) => (
                            <button
                              type="button"
                              class="flex w-full items-center justify-between gap-2 rounded-lg px-2.5 py-1.5 text-left text-12-regular transition-colors"
                              classList={{
                                "bg-v2-background-bg-layer-02 text-v2-text-text-base": idx() === mentionIndex(),
                                "hover:bg-v2-background-bg-layer-01 text-v2-text-text-muted": idx() !== mentionIndex(),
                              }}
                              onMouseEnter={() => setMentionIndex(idx())}
                              onMouseDown={(event) => {
                                event.preventDefault()
                                pickMention(item)
                              }}
                            >
                              <span class="flex min-w-0 items-center gap-2">
                                <Show
                                  when={item.kind === "file"}
                                  fallback={
                                    item.kind === "changes" ? (
                                      <GitBranchIcon class="size-3.5 shrink-0 miao-accent-text" />
                                    ) : (
                                      <LayersIcon class="size-3.5 shrink-0 miao-accent-text" />
                                    )
                                  }
                                >
                                  <FileCodeIcon class="size-3.5 shrink-0 text-v2-text-text-muted" />
                                </Show>
                                <span class="truncate font-mono text-12-medium text-v2-text-text-base">{item.label}</span>
                              </span>
                              <span class="max-w-[55%] shrink-0 truncate font-mono text-[10.5px] text-v2-text-text-faint">
                                {item.kind === "changes"
                                  ? desktop.t("composer.mentionChanges", { count: item.detail ?? "0" })
                                  : item.kind === "artifacts"
                                    ? desktop.t("composer.mentionArtifacts", { count: item.detail ?? "0" })
                                    : (item.detail ?? "")}
                              </span>
                            </button>
                          )}
                        </For>
                      </div>
                    </Show>
                    <Show when={mentions().length > 0 || attached().length > 0}>
                      <div class="flex flex-wrap gap-1.5 px-4 pt-3">
                        <For each={mentions()}>
                          {(item) => (
                            <span class="miao-accent-pill inline-flex max-w-[240px] items-center gap-1 rounded-lg px-2 py-0.5 font-mono text-[11px]">
                              <Show
                                when={item.kind === "file"}
                                fallback={<GitBranchIcon class="size-3 shrink-0" />}
                              >
                                <FileCodeIcon class="size-3 shrink-0" />
                              </Show>
                              <span class="truncate" title={item.path ?? item.label}>
                                {item.kind === "file" ? `@${item.label}` : item.label}
                              </span>
                              <button
                                type="button"
                                class="ml-0.5 opacity-70 hover:opacity-100"
                                onClick={() => setMentions((prev) => prev.filter((m) => m.id !== item.id))}
                              >
                                ×
                              </button>
                            </span>
                          )}
                        </For>
                        <For each={attached()}>
                          {(item, idx) => (
                            <div class="flex items-center gap-1.5 rounded-lg border border-v2-border-border-muted bg-v2-background-bg-layer-01 px-2 py-1 text-11-regular">
                              <Show when={item.mime.startsWith("image/") && item.data}>
                                <img
                                  src={`data:${item.mime};base64,${item.data}`}
                                  alt={item.name}
                                  class="size-6 rounded object-cover"
                                />
                              </Show>
                              <span class="max-w-[140px] truncate">{item.name}</span>
                              <button
                                type="button"
                                class="text-v2-text-text-faint hover:text-v2-text-text-base"
                                onClick={() => setAttached((prev) => prev.filter((_, i) => i !== idx()))}
                              >
                                ×
                              </button>
                            </div>
                          )}
                        </For>
                      </div>
                    </Show>
                    <textarea
                      ref={composer}
                      class="max-h-48 min-h-[92px] w-full resize-none bg-transparent px-4 pt-4 text-[15px] leading-relaxed outline-none placeholder:text-v2-text-text-faint"
                      placeholder={desktop.t("composer.placeholder")}
                      value={draft()}
                      rows={3}
                      onInput={(event) => {
                        welcomeIme.onInput(event.isComposing)
                        setMentionDismissed(undefined)
                        setDraft(event.currentTarget.value)
                        setCursorPos(event.currentTarget.selectionStart ?? event.currentTarget.value.length)
                      }}
                      onClick={(event) => setCursorPos(event.currentTarget.selectionStart ?? event.currentTarget.value.length)}
                      onKeyUp={(event) => setCursorPos(event.currentTarget.selectionStart ?? event.currentTarget.value.length)}
                      onCompositionStart={welcomeIme.onCompositionStart}
                      onCompositionUpdate={welcomeIme.onCompositionUpdate}
                      onCompositionEnd={(event) => {
                        welcomeIme.onCompositionEnd()
                        setDraft(event.currentTarget.value)
                        setCursorPos(event.currentTarget.selectionStart ?? event.currentTarget.value.length)
                      }}
                      onBlur={welcomeIme.onBlur}
                      onPaste={(event) => {
                        if (event.clipboardData?.files.length) {
                          event.preventDefault()
                          void attach(event.clipboardData.files)
                          return
                        }
                        const pasted = event.clipboardData?.getData("text/plain") ?? ""
                        if (shouldConvertPasteToBlob(pasted)) {
                          event.preventDefault()
                          void handleLargeTextPaste(pasted)
                        }
                      }}
                      onKeyDown={(event) => {
                        if (welcomeIme.isImeComposing(event)) return
                        if (handleMentionKeyDown(event, event.currentTarget)) return
                        if (event.key === "Escape") event.currentTarget.blur()
                        if (event.key === "Enter") {
                          if (event.shiftKey) return
                          if (event.altKey) {
                            event.preventDefault()
                            insertNewlineAtCursor(event.currentTarget)
                            return
                          }
                          event.preventDefault()
                          const live = event.currentTarget.value
                          if (live !== draft()) setDraft(live)
                          void submit(live)
                        }
                      }}
                    />
                    <div class="flex items-center justify-between gap-2 border-t border-v2-border-border-muted/45 px-3 py-2.5">
                      <div class="flex flex-wrap items-center gap-1">
                        <button
                          type="button"
                          class="miao-press inline-flex size-7 items-center justify-center rounded-lg text-v2-text-text-muted hover:bg-v2-background-bg-layer-01 hover:text-v2-text-text-base"
                          title={desktop.t("composer.attach")}
                          onClick={() => void openAttachmentPicker()}
                        >
                          <PaperclipIcon class="size-3.5" />
                        </button>
                        <button
                          type="button"
                          class="miao-press inline-flex size-7 items-center justify-center rounded-lg font-mono text-[13px] font-semibold text-v2-text-text-muted hover:bg-v2-background-bg-layer-01 hover:text-v2-text-text-base"
                          title={desktop.t("composer.mention")}
                          onClick={triggerMentionInsert}
                        >
                          @
                        </button>
                        <Show when={!selectedAcpAgent()}>
                          <Show
                            when={catalog().length > 0 || modelHistory().length > 0}
                            fallback={
                              <button
                                type="button"
                                class="miao-press miao-accent-pill inline-flex h-7 items-center gap-1.5 rounded-lg px-2.5 text-11-medium hover:opacity-90"
                                onClick={() => setProvidersOpen(true)}
                              >
                                <KeyIcon class="size-3 shrink-0" />
                                <span>{desktop.t("providers.configureCta")}</span>
                              </button>
                            }
                          >
                            <button
                              type="button"
                              class="miao-press inline-flex h-7 max-w-[220px] items-center gap-1.5 rounded-lg border border-v2-border-border-muted/70 bg-v2-background-bg-deep/60 px-2.5 text-11-medium text-v2-text-text-base hover:border-v2-border-border-strong hover:bg-v2-background-bg-layer-01"
                              onClick={() => setModelPickerOpen(true)}
                            >
                              <ProviderIcon provider={activeProvider()} model={activeModelLabel()} class="size-3.5 shrink-0 miao-accent-text" />
                              <span class="truncate">{activeModelLabel()}</span>
                              <ChevronDownIcon class="size-3 shrink-0 text-v2-text-text-faint" />
                            </button>
                          </Show>
                        </Show>
                        <Show when={acpAgents().length > 0}>
                          <div class="relative">
                            <button
                              type="button"
                              class="miao-press inline-flex h-7 max-w-[200px] items-center gap-1.5 rounded-lg border px-2.5 text-11-medium transition-colors"
                              classList={{
                                "miao-accent-border miao-accent-pill": Boolean(selectedAcpAgent()),
                                "border-v2-border-border-muted/70 bg-v2-background-bg-deep/60 text-v2-text-text-muted hover:border-v2-border-border-strong hover:text-v2-text-text-base": !selectedAcpAgent(),
                              }}
                              title={desktop.isZh() ? "通过官方本地 CLI (ACP) 复用本机订阅额度" : "Run official local CLI via ACP using your own subscription"}
                              onClick={() => setAcpMenuOpen((v) => !v)}
                            >
                              <TerminalIcon class="size-3 shrink-0 opacity-85" />
                              <span class="truncate">
                                {selectedAcpAgent()
                                  ? selectedAcpAgent()!.label
                                  : availableAcpAgents().length > 0
                                    ? desktop.isZh()
                                      ? `本地 CLI (${availableAcpAgents().length})`
                                      : `Local CLI (${availableAcpAgents().length})`
                                    : desktop.isZh()
                                      ? "本地 CLI (ACP)"
                                      : "Local CLI (ACP)"}
                              </span>
                              <ChevronDownIcon class="size-2.5 shrink-0 opacity-65" />
                            </button>
                            <Show when={acpMenuOpen()}>
                              <div class="fixed inset-0 z-30" onClick={() => setAcpMenuOpen(false)} />
                              <div class="miao-popover-enter absolute bottom-full left-0 z-40 mb-1.5 w-72 rounded-2xl border border-v2-border-border-muted bg-v2-background-bg-base p-1.5 shadow-xl">
                                <div class="px-2 py-1 text-[10px] font-medium text-v2-text-text-faint">
                                  {desktop.isZh() ? "切换执行引擎 · 官方本地 CLI (ACP)" : "Execution Host · Official Local CLI (ACP)"}
                                </div>
                                <button
                                  type="button"
                                  class="flex w-full items-center justify-between gap-2 rounded-xl px-2.5 py-1.5 text-left text-11-medium hover:bg-v2-background-bg-layer-01"
                                  classList={{ "bg-v2-background-bg-layer-01/70 miao-accent-text": !selectedAcpAgent() }}
                                  onClick={() => {
                                    setSelectedAcpAgentId(undefined)
                                    setAcpMenuOpen(false)
                                  }}
                                >
                                  <span>{desktop.isZh() ? "Miao 原生引擎" : "Miao Native Engine"}</span>
                                  <Show when={!selectedAcpAgent()}>
                                    <CheckCircleIcon class="size-3 shrink-0 miao-accent-text" />
                                  </Show>
                                </button>
                                <div class="my-1 border-t border-v2-border-border-muted/60" />
                                <For each={acpAgents()}>
                                  {(agent) => (
                                    <button
                                      type="button"
                                      disabled={!agent.available}
                                      class="flex w-full items-start justify-between gap-2 rounded-xl px-2.5 py-1.5 text-left hover:bg-v2-background-bg-layer-01 disabled:cursor-not-allowed disabled:opacity-45"
                                      classList={{ "bg-v2-background-bg-layer-01/70": selectedAcpAgent()?.id === agent.id }}
                                      onClick={() => startAcpChat(agent.id)}
                                    >
                                      <span class="min-w-0 flex-1">
                                        <span class="flex items-center gap-1.5 text-11-medium text-v2-text-text-base">
                                          <span class="truncate">{agent.label}</span>
                                          <span
                                            class="shrink-0 rounded-full px-1.5 py-0.5 text-[9.5px]"
                                            classList={{
                                              "miao-accent-pill": agent.available,
                                              "bg-v2-background-bg-layer-02 text-v2-text-text-faint": !agent.available,
                                            }}
                                          >
                                            {agent.available
                                              ? desktop.isZh()
                                                ? "本机就绪"
                                                : "Ready"
                                              : desktop.isZh()
                                                ? "未安装"
                                                : "Not installed"}
                                          </span>
                                        </span>
                                        <span class="mt-0.5 block truncate font-mono text-[10px] text-v2-text-text-faint">
                                          {agent.command.join(" ")}
                                        </span>
                                      </span>
                                      <Show when={selectedAcpAgent()?.id === agent.id}>
                                        <CheckCircleIcon class="mt-0.5 size-3 shrink-0 miao-accent-text" />
                                      </Show>
                                    </button>
                                  )}
                                </For>
                                <div class="mt-1 border-t border-v2-border-border-muted/60 pt-1">
                                  <button
                                    type="button"
                                    class="flex w-full items-center justify-between rounded-xl px-2.5 py-1.5 text-left text-[11px] text-v2-text-text-muted hover:bg-v2-background-bg-layer-01 hover:text-v2-text-text-base"
                                    onClick={() => {
                                      setAcpMenuOpen(false)
                                      setSettingsTab("general")
                                      setSettingsOpen(true)
                                    }}
                                  >
                                    <span>{desktop.isZh() ? "在设置中管理 / 探测外部 ACP 代理…" : "Manage & probe External ACP Agents…"}</span>
                                    <ArrowUpRightIcon class="size-3 shrink-0" />
                                  </button>
                                </div>
                              </div>
                            </Show>
                          </div>
                        </Show>
                        <Show when={selectedAcpAgent()}>
                          {renderAcpModelAndThoughtPickers()}
                        </Show>
                        <Show when={!selectedAcpAgent() && activeModelVariants().length > 0}>
                          <div class="relative">
                            <button
                              type="button"
                              class="miao-press inline-flex h-7 items-center gap-1 rounded-lg border px-2 text-11-medium transition-colors"
                              classList={{
                                "miao-accent-border miao-accent-pill": Boolean(selectedVariant()),
                                "border-v2-border-border-muted/70 bg-v2-background-bg-deep/60 text-v2-text-text-muted hover:border-v2-border-border-strong hover:text-v2-text-text-base": !selectedVariant(),
                              }}
                              title={`${desktop.t("composer.effort")}: ${activeModelVariants().join(" / ")}`}
                              onClick={() => setEffortMenuOpen((v) => !v)}
                            >
                              <BrainIcon class="size-3 shrink-0 opacity-85" />
                              <span>{formatEffortLabel(selectedVariant())}</span>
                              <ChevronDownIcon class="size-2.5 shrink-0 opacity-65" />
                            </button>
                            <Show when={effortMenuOpen()}>
                              <div class="fixed inset-0 z-30" onClick={() => setEffortMenuOpen(false)} />
                              <div class="miao-popover-enter absolute bottom-full left-0 z-40 mb-1.5 min-w-[144px] rounded-xl border border-v2-border-border-muted bg-v2-background-bg-base p-1 shadow-xl">
                                <div class="px-2 py-1 text-[10px] font-medium text-v2-text-text-faint">
                                  {desktop.t("composer.effort")}
                                </div>
                                <button
                                  type="button"
                                  class="flex w-full items-center justify-between gap-2 rounded-lg px-2.5 py-1.5 text-left text-11-medium hover:bg-v2-background-bg-layer-01"
                                  classList={{
                                    "miao-accent-text bg-v2-background-bg-layer-01/70": !selectedVariant(),
                                    "text-v2-text-text-base": Boolean(selectedVariant()),
                                  }}
                                  onClick={() => void selectVariant(undefined)}
                                >
                                  <span>{desktop.t("composer.effortDefault")}</span>
                                  <Show when={!selectedVariant()}>
                                    <CheckCircleIcon class="size-3 shrink-0 miao-accent-text" />
                                  </Show>
                                </button>
                                <For each={activeModelVariants()}>
                                  {(variant) => (
                                    <button
                                      type="button"
                                      class="flex w-full items-center justify-between gap-2 rounded-lg px-2.5 py-1.5 text-left text-11-medium hover:bg-v2-background-bg-layer-01"
                                      classList={{
                                        "miao-accent-text bg-v2-background-bg-layer-01/70": selectedVariant() === variant,
                                        "text-v2-text-text-base": selectedVariant() !== variant,
                                      }}
                                      onClick={() => void selectVariant(variant)}
                                    >
                                      <span>{formatEffortLabel(variant)}</span>
                                      <Show when={selectedVariant() === variant}>
                                        <CheckCircleIcon class="size-3 shrink-0 miao-accent-text" />
                                      </Show>
                                    </button>
                                  )}
                                </For>
                              </div>
                            </Show>
                          </div>
                        </Show>
                        <div class="relative">
                          <button
                            type="button"
                            class="miao-press inline-flex h-7 items-center gap-1 rounded-lg border px-2 text-11-medium transition-colors"
                            classList={{
                              "miao-accent-border miao-accent-pill": activeGuardrail() === "full",
                              "border-v2-border-border-muted/70 bg-v2-background-bg-deep/60 text-v2-text-text-muted hover:border-v2-border-border-strong hover:text-v2-text-text-base": activeGuardrail() !== "full",
                            }}
                            title={desktop.t("guardrail.title")}
                            onClick={() => setGuardrailMenuOpen((v) => !v)}
                          >
                            <Show when={activeGuardrail() === "plan"}>
                              <CompassIcon class="size-3 shrink-0 opacity-85" />
                            </Show>
                            <Show when={activeGuardrail() === "ask" || activeGuardrail() === "assist"}>
                              <ShieldIcon class="size-3 shrink-0 opacity-85" />
                            </Show>
                            <Show when={activeGuardrail() === "full"}>
                              <WrenchIcon class="size-3 shrink-0 opacity-90" />
                            </Show>
                            <span>{guardrailLabel(activeGuardrail())}</span>
                            <ChevronDownIcon class="size-2.5 shrink-0 opacity-65" />
                          </button>
                          <Show when={guardrailMenuOpen()}>
                            <div class="fixed inset-0 z-30" onClick={() => setGuardrailMenuOpen(false)} />
                            <div class="miao-popover-enter absolute bottom-full left-0 z-40 mb-1.5 w-64 rounded-xl border border-v2-border-border-muted bg-v2-background-bg-base p-1 shadow-xl">
                              <div class="px-2 py-1 text-[10px] font-medium text-v2-text-text-faint">
                                {desktop.t("guardrail.title")}
                              </div>
                              {(["ask", "assist", "full", "plan"] as const).map((tier) => (
                                <button
                                  type="button"
                                  class="flex w-full items-start justify-between gap-2 rounded-lg px-2.5 py-1.5 text-left hover:bg-v2-background-bg-layer-01"
                                  classList={{
                                    "bg-v2-background-bg-layer-01/70": activeGuardrail() === tier,
                                  }}
                                  onClick={() => void selectGuardrailTier(tier)}
                                >
                                  <span class="min-w-0 flex-1">
                                    <span
                                      class="block text-11-medium"
                                      classList={{
                                        "miao-accent-text": activeGuardrail() === tier,
                                        "text-v2-text-text-base": activeGuardrail() !== tier,
                                      }}
                                    >
                                      {guardrailLabel(tier)}
                                    </span>
                                    <span class="block text-[10px] leading-snug text-v2-text-text-faint">
                                      {guardrailDescription(tier)}
                                    </span>
                                  </span>
                                  <Show when={activeGuardrail() === tier}>
                                    <CheckCircleIcon class="mt-0.5 size-3 shrink-0 miao-accent-text" />
                                  </Show>
                                </button>
                              ))}
                            </div>
                          </Show>
                        </div>
                      </div>
                      <button
                        type="button"
                        class="miao-press flex size-8 items-center justify-center rounded-full bg-v2-text-text-base text-v2-background-bg-base hover:opacity-85 disabled:opacity-25"
                        title={language.t("desktop.surface.action.send")}
                        disabled={sendDisabled()}
                        onClick={() => void submit(draft())}
                      >
                        <SendIcon class="size-3.5" />
                      </button>
                    </div>
                    </div>
                  </div>

                  {/* Architectural 2x2 Starter Grid (mtty.dev editorial look) */}
                  <div class={`mt-5 grid w-full grid-cols-1 gap-2.5 sm:grid-cols-2 ${playWelcomeHero() ? "miao-hero-delay-2" : ""}`}>
                    <For each={STARTER_KEYS}>
                      {(key, idx) => (
                        <button
                          type="button"
                          class="miao-starter-card group flex items-center justify-between gap-3 rounded-xl border border-v2-border-border-muted/75 bg-v2-background-bg-base px-3.5 py-3 text-left text-12-regular text-v2-text-text-muted hover:border-v2-border-border-strong hover:text-v2-text-text-base"
                          onClick={() => void submit(desktop.t(key))}
                        >
                          <div class="flex min-w-0 items-center gap-2.5">
                            <span class="miao-starter-icon inline-flex size-7 shrink-0 items-center justify-center rounded-lg bg-v2-background-bg-deep text-v2-text-text-muted transition-colors duration-200">
                              <Show when={idx() === 0}>
                                <GitBranchIcon class="size-3.5" />
                              </Show>
                              <Show when={idx() === 1}>
                                <TerminalIcon class="size-3.5" />
                              </Show>
                              <Show when={idx() === 2}>
                                <LayersIcon class="size-3.5" />
                              </Show>
                              <Show when={idx() === 3}>
                                <ListChecksIcon class="size-3.5" />
                              </Show>
                            </span>
                            <span class="truncate">{desktop.t(key)}</span>
                          </div>
                          <ArrowUpRightIcon class="size-3.5 shrink-0 text-v2-text-text-faint transition-transform duration-200 group-hover:-translate-y-0.5 group-hover:translate-x-0.5 group-hover:text-v2-text-text-base" />
                        </button>
                      )}
                    </For>
                  </div>
                </div>
              </div>
            }
          >
            {/* Scrollable Execution Timeline */}
            <div
              ref={(el) => {
                scroller = el
                scrollToBottom(true)
              }}
              onScroll={(event) => {
                if (programmaticScroll) return
                pinnedToBottom = isNearBottom(event.currentTarget)
              }}
              class="min-h-0 flex-1 overflow-y-auto"
            >
              <div
                ref={(el) => {
                  transcriptResizeObserver?.disconnect()
                  if (typeof ResizeObserver !== "undefined") {
                    transcriptResizeObserver = new ResizeObserver(() => {
                      if (pinnedToBottom) applyScrollBottom()
                    })
                    transcriptResizeObserver.observe(el)
                  }
                }}
                class="mx-auto flex w-full max-w-[760px] flex-col gap-5 px-6 py-7"
              >
                <Show
                  when={activeAcpSession()}
                  fallback={
                    <>
                <Show when={(state()?.revertedCount ?? 0) > 0}>
                  <div class="miao-accent-surface flex items-center justify-between gap-3 rounded-xl border px-3.5 py-2 text-11-medium text-v2-text-text-base">
                    <span class="inline-flex items-center gap-2">
                      <HistoryIcon class="size-3.5 shrink-0 miao-accent-text" />
                      <span>{desktop.t("checkpoint.revertedBanner", { count: state()?.revertedCount ?? 0 })}</span>
                    </span>
                    <button
                      type="button"
                      disabled={unreverting() || view().running}
                      class="miao-press shrink-0 rounded-lg miao-accent-bg px-2.5 py-1 text-[11px] font-medium text-white hover:opacity-90 disabled:opacity-40"
                      onClick={() => void handleUnrevert()}
                    >
                      {unreverting() ? desktop.t("checkpoint.unreverting") : desktop.t("checkpoint.unrevert")}
                    </button>
                  </div>
                </Show>
                <Show when={loadingSession() && view().timeline.length === 0}>
                  <div class="flex items-center justify-center py-20 text-12-regular text-v2-text-text-faint">
                    <span class="size-2 animate-pulse rounded-full miao-accent-bg" />
                  </div>
                </Show>
                <Show when={threadSearchOpen()}>
                  <div class="sticky top-2 z-20 flex items-center gap-1.5 rounded-xl border border-v2-border-border-strong/80 bg-v2-background-bg-base/95 px-2.5 py-1.5 shadow-lg backdrop-blur-sm">
                    <input
                      ref={threadSearchInput}
                      type="text"
                      class="min-w-0 flex-1 bg-transparent text-[12px] text-v2-text-text-base outline-none placeholder:text-v2-text-text-faint"
                      placeholder={desktop.t("search.placeholder")}
                      value={threadSearchQuery()}
                      onInput={(event) => {
                        setThreadSearchQuery(event.currentTarget.value)
                        setThreadSearchCursor(0)
                        const next = findTimelineMatches(view().timeline, event.currentTarget.value)
                        scrollToTimelineIndex(next[0]?.timelineIndex)
                      }}
                      onKeyDown={(event) => {
                        if (event.key === "Escape") {
                          event.preventDefault()
                          setThreadSearchOpen(false)
                          return
                        }
                        if (event.key === "Enter") {
                          event.preventDefault()
                          stepThreadSearch(event.shiftKey ? -1 : 1)
                        }
                      }}
                    />
                    <span class="shrink-0 font-mono text-[11px] text-v2-text-text-faint">
                      {threadSearchMatches().length > 0
                        ? `${((threadSearchCursor() % threadSearchMatches().length) + threadSearchMatches().length) % threadSearchMatches().length + 1} / ${threadSearchMatches().length}`
                        : threadSearchQuery().trim()
                          ? desktop.t("search.noMatches")
                          : ""}
                    </span>
                    <button
                      type="button"
                      disabled={threadSearchMatches().length === 0}
                      class="miao-press rounded-md px-1.5 py-0.5 text-[11px] text-v2-text-text-muted hover:bg-v2-background-bg-layer-01 disabled:opacity-35"
                      title={desktop.t("search.prev")}
                      onClick={() => stepThreadSearch(-1)}
                    >
                      ↑
                    </button>
                    <button
                      type="button"
                      disabled={threadSearchMatches().length === 0}
                      class="miao-press rounded-md px-1.5 py-0.5 text-[11px] text-v2-text-text-muted hover:bg-v2-background-bg-layer-01 disabled:opacity-35"
                      title={desktop.t("search.next")}
                      onClick={() => stepThreadSearch(1)}
                    >
                      ↓
                    </button>
                    <button
                      type="button"
                      class="miao-press rounded-md px-1.5 py-0.5 text-[11px] text-v2-text-text-faint hover:text-v2-text-text-base"
                      title={desktop.t("search.close")}
                      onClick={() => setThreadSearchOpen(false)}
                    >
                      ×
                    </button>
                  </div>
                </Show>
                <Index each={view().timeline}>
                  {(item, idx) => (
                    <div
                      data-timeline-idx={idx}
                      class="contents"
                      classList={{
                        "block rounded-2xl ring-2 ring-amber-500/70 ring-offset-2 ring-offset-v2-background-bg-deep":
                          activeSearchTimelineIdx() === idx,
                      }}
                    >
                      <Show when={item().kind === "user" ? item() : undefined}>
                        {(user) => {
                          const entry = () => user() as Extract<ReturnType<typeof item>, { kind: "user" }>
                          const parsedPrompt = () => splitLocalAttachmentsFromPrompt(entry().text)
                          return (
                            <div class="group flex flex-col items-end">
                              <Show when={entry().attachments.length > 0 || parsedPrompt().files.length > 0}>
                                <div class="mb-1.5 flex max-w-[82%] flex-wrap justify-end gap-2">
                                  <For each={entry().attachments}>
                                    {(att) => (
                                      <Show
                                        when={att.mime.startsWith("image/")}
                                        fallback={
                                          <div class="inline-flex max-w-full items-center gap-1.5 rounded-lg border border-v2-border-border-muted bg-v2-background-bg-layer-01 px-2.5 py-1 text-11-regular text-v2-text-text-muted">
                                            <FileCodeIcon class="size-3.5 shrink-0" />
                                            <span class="truncate">{att.name ?? att.mime}</span>
                                          </div>
                                        }
                                      >
                                        <button
                                          type="button"
                                          class="overflow-hidden rounded-xl border border-v2-border-border-muted transition-transform hover:scale-[1.02]"
                                          onClick={() => setLightbox(att)}
                                        >
                                          <img
                                            src={`data:${att.mime};base64,${att.data}`}
                                            alt={att.name ?? "attachment"}
                                            class="max-h-36 max-w-52 object-cover"
                                          />
                                        </button>
                                      </Show>
                                    )}
                                  </For>
                                  <For each={parsedPrompt().files}>
                                    {(file) => (
                                      <button
                                        type="button"
                                        title={file.localPath}
                                        class="inline-flex max-w-full items-center gap-1.5 rounded-lg border border-v2-border-border-muted bg-v2-background-bg-layer-01 px-2.5 py-1 text-11-regular text-v2-text-text-muted transition-colors hover:border-v2-border-border-strong hover:text-v2-text-text-base"
                                        onClick={() => void handlePreviewPath(file.localPath)}
                                      >
                                        <FileCodeIcon class="size-3.5 shrink-0" />
                                        <span class="truncate">{file.name}</span>
                                      </button>
                                    )}
                                  </For>
                                </div>
                              </Show>
                              <Show when={parsedPrompt().body || parsedPrompt().files.length > 0}>
                                <Show when={parsedPrompt().body}>
                                  <div class="miao-user-bubble max-w-[82%] whitespace-pre-wrap bg-v2-background-bg-layer-02 px-4 py-2.5">
                                    {parsedPrompt().body}
                                  </div>
                                </Show>
                                <div class="flex items-center gap-1">
                                  <Show when={!view().running && entry().seq > 0}>
                                    <button
                                      type="button"
                                      class="mt-1 inline-flex items-center gap-1 rounded px-1.5 py-0.5 text-10-regular text-v2-text-text-faint opacity-0 transition-opacity hover:bg-v2-background-bg-layer-01 hover:text-v2-text-text-base group-hover:opacity-100"
                                      title={desktop.t("checkpoint.revert")}
                                      onClick={() => void openRevertDialog(entry().seq, entry().text)}
                                    >
                                      <HistoryIcon class="size-3" />
                                      <span>{desktop.t("checkpoint.revert")}</span>
                                    </button>
                                  </Show>
                                  <CopyButton text={entry().text} />
                                </div>
                              </Show>
                            </div>
                          )
                        }}
                      </Show>

                      <Show when={item().kind === "thinking" ? item() : undefined}>
                        {(think) => <ThinkingBlock text={(think() as Extract<ReturnType<typeof item>, { kind: "thinking" }>).text} />}
                      </Show>

                      <Show when={item().kind === "toolGroup" ? item() : undefined}>
                        {(group) => (
                          <ToolGroupCard
                            calls={(group() as Extract<ReturnType<typeof item>, { kind: "toolGroup" }>).calls}
                            onInspectPath={handleInspectPath}
                          />
                        )}
                      </Show>

                      <Show when={item().kind === "assistant" ? item() : undefined}>
                        {(assistant) => {
                          const entry = () => assistant() as Extract<ReturnType<typeof item>, { kind: "assistant" }>
                          return (
                            <div class="group flex gap-3.5">
                              <MiaoCatIcon class="mt-1 size-6 shrink-0" />
                              <div class="miao-chat-prose min-w-0 flex-1">
                                <Markdown text={entry().text} />
                                <CopyButton text={entry().text} />
                              </div>
                            </div>
                          )
                        }}
                      </Show>

                      <Show when={item().kind === "failure" ? item() : undefined}>
                        {(failure) => (
                          <div class="miao-rust-surface inline-flex items-center gap-2 rounded-xl border px-3 py-2 text-12-regular">
                            <AlertCircleIcon class="size-4 shrink-0" />
                            <span>
                              {language.t("desktop.surface.transcript.runFailed", {
                                reason: (failure() as Extract<ReturnType<typeof item>, { kind: "failure" }>).reason,
                              })}
                            </span>
                          </div>
                        )}
                      </Show>
                    </div>
                  )}
                </Index>

                {/* Live Streaming Thinking (strictly gated on active run) */}
                <Show when={view().running && streamingThinking() ? streamingThinking() : ""}>
                  {(text) => <ThinkingBlock text={text()} live={true} />}
                </Show>

                {/* Live Streaming Answer (strictly gated on active run) */}
                <Show when={view().running && streamingText() ? streamingText() : ""}>
                  {(text) => (
                    <div class="flex gap-3.5 py-1">
                      <MiaoCatIcon class="mt-1 size-6 shrink-0" />
                      <div class="miao-chat-prose min-w-0 flex-1">
                        <Markdown text={text()} streaming={true} />
                      </div>
                    </div>
                  )}
                </Show>

                {/* Pending Interactive Approvals */}
                <For each={view().pendingApprovals}>
                  {(approval) => (
                    <ApprovalCard
                      approval={approval}
                      busy={actionBusy()}
                      onDecide={(decision) => void decideApproval(approval, decision)}
                    />
                  )}
                </For>

                {/* Pending Interactive Questions */}
                <For each={view().pendingQuestions}>
                  {(question) => (
                    <QuestionCard
                      question={question}
                      busy={actionBusy()}
                      onSubmit={(answers) => void answerQuestion(question, answers)}
                      onDismiss={() => void dismissQuestion(question)}
                    />
                  )}
                </For>

                {/* Always-Visible Live Activity Card (keeps users informed during rendering, long tools, and turns) */}
                <Show
                  when={
                    view().pendingApprovals.length === 0 &&
                    view().pendingQuestions.length === 0 &&
                    liveActivityBanner()
                      ? liveActivityBanner()
                      : undefined
                  }
                >
                  {(banner) => (
                    <div class="miao-accent-surface flex items-start justify-between gap-3 rounded-2xl border px-3.5 py-2.5">
                      <div class="flex min-w-0 flex-1 items-start gap-2.5">
                        <span class="relative mt-1.5 flex size-2.5 shrink-0">
                          <span class="absolute inline-flex h-full w-full animate-ping rounded-full miao-accent-bg opacity-60" />
                          <span class="relative inline-flex size-2.5 rounded-full miao-accent-bg" />
                        </span>
                        <div class="min-w-0 flex-1">
                          <div class="flex flex-wrap items-center gap-1.5 text-12-medium text-v2-text-text-base">
                            <span>{banner().title}</span>
                            <Show when={banner().toolCount}>
                              {(count) => (
                                <span class="miao-accent-pill rounded-full px-1.5 py-0.5 font-mono text-[10px] leading-none">
                                  ×{count()}
                                </span>
                              )}
                            </Show>
                            <Show when={banner().elapsedLabel}>
                              {(elapsed) => (
                                <span class="rounded-full bg-v2-background-bg-base/80 px-1.5 py-0.5 font-mono text-[10.5px] text-v2-text-text-muted">
                                  {desktop.isZh() ? `已用 ${elapsed()}` : elapsed()}
                                </span>
                              )}
                            </Show>
                          </div>
                          <Show when={banner().detail}>
                            {(detail) => (
                              <div class="mt-0.5 truncate font-mono text-[11px] text-v2-text-text-muted" title={detail()}>
                                {detail()}
                              </div>
                            )}
                          </Show>
                          <Show when={banner().outputLine}>
                            {(line) => (
                              <div class="mt-1 truncate rounded-md bg-v2-background-bg-base/75 px-2 py-1 font-mono text-[10.5px] text-v2-text-text-faint" title={line()}>
                                ▸ {line()}
                              </div>
                            )}
                          </Show>
                        </div>
                      </div>
                      <Show when={view().running && selected()}>
                        <button
                          type="button"
                          class="miao-press shrink-0 rounded-lg border border-v2-border-border-muted bg-v2-background-bg-base/80 px-2 py-1 text-[11px] font-medium text-v2-text-text-muted hover:border-v2-border-border-strong hover:text-v2-text-text-base"
                          onClick={() => selected() && void reader.cancel(selected()!).catch(fail)}
                        >
                          {language.t("desktop.surface.action.stop")}
                        </button>
                      </Show>
                    </div>
                  )}
                </Show>
                    </>
                  }
                >
                  {(acpSession) => (
                    <div class="flex flex-col gap-5">
                      <div class="flex flex-wrap items-center justify-between gap-2 rounded-2xl border border-v2-border-border-muted/80 bg-v2-background-bg-base/90 px-4 py-3">
                        <div class="min-w-0 flex-1">
                          <div class="flex flex-wrap items-center gap-1.5">
                            <span class="miao-accent-pill rounded-full px-2 py-0.5 text-[10.5px] font-medium">
                              {desktop.isZh() ? "外部 ACP 代理" : "External Agent"} · {acpSession().agentLabel}
                            </span>
                            <Show when={activeAcpModelInfo().tier ?? acpSession().tier}>
                              {(tier) => (
                                <span
                                  class="rounded-full px-2 py-0.5 text-[10px] font-medium"
                                  style={{ background: "rgba(16, 185, 129, 0.12)", color: "#059669" }}
                                >
                                  {tier()}
                                </span>
                              )}
                            </Show>
                            <button
                              type="button"
                              class="miao-press inline-flex items-center gap-1 rounded-full border border-v2-border-border-muted bg-v2-background-bg-layer-01/80 px-2 py-0.5 text-[10px] font-medium text-v2-text-text-base hover:border-v2-border-border-strong"
                              onClick={() => {
                                const id = acpSession().agentId
                                if (activeAcpModelInfo().choices.length === 0) void ensureAcpAgentMeta(id)
                                setAcpModelMenuOpen(true)
                              }}
                            >
                              <SparklesIcon class="size-2.5 shrink-0 miao-accent-text" />
                              <span>
                                {selectedAcpModelLabel() ?? (desktop.isZh() ? "选择模型" : "Select model")}
                                {selectedAcpThoughtLabel() ? ` · ${selectedAcpThoughtLabel()}` : ""}
                              </span>
                            </button>
                            <span class="rounded-full bg-v2-background-bg-layer-01 px-2 py-0.5 font-mono text-[10px] text-v2-text-text-muted">
                              BYO Subscription · Isolated Subprocess
                            </span>
                            <Show when={acpSession().effectivePermission}>
                              {(perm) => (
                                <span class="rounded-full border border-v2-border-border-muted px-2 py-0.5 font-mono text-[10px] text-v2-text-text-faint">
                                  ceiling: {perm()}
                                </span>
                              )}
                            </Show>
                          </div>
                          <div class="mt-1 text-[11px] text-v2-text-text-faint">
                            {desktop.isZh()
                              ? "直接调用本机未修改的官方 CLI（不触碰 OAuth token），与 Miao 原生会话隔离，不支持原生 checkpoint 回滚。"
                              : "Delegates directly to your unmodified local official CLI over ACP (no OAuth token sharing); isolated from native miao checkpoints."}
                          </div>
                          <Show when={(acpSession().honestyMatrix?.length ?? 0) > 0}>
                            <div class="mt-2 flex flex-wrap gap-1.5">
                              <For each={acpSession().honestyMatrix ?? []}>
                                {(cap) => (
                                  <span
                                    title={cap.disabled_reason ?? cap.label}
                                    class="rounded-full border px-2 py-0.5 text-[10px]"
                                    classList={{
                                      "border-v2-border-border-muted/60 bg-v2-background-bg-layer-01/50 text-v2-text-text-faint opacity-70": !cap.supported,
                                    }}
                                    style={
                                      cap.supported
                                        ? {
                                            background: "rgba(16, 185, 129, 0.1)",
                                            "border-color": "rgba(16, 185, 129, 0.35)",
                                            color: "#059669",
                                          }
                                        : undefined
                                    }
                                  >
                                    {cap.label}: {cap.supported ? (desktop.isZh() ? "支持" : "Yes") : (desktop.isZh() ? "未声明" : "Unavailable")}
                                  </span>
                                )}
                              </For>
                            </div>
                          </Show>
                        </div>
                        <button
                          type="button"
                          class="miao-press shrink-0 rounded-lg border border-v2-border-border-muted px-2.5 py-1 text-[11px] text-v2-text-text-muted hover:bg-v2-background-bg-layer-01 hover:text-v2-text-text-base"
                          onClick={() => startNewDraft()}
                        >
                          {desktop.isZh() ? "切回 Miao 原生" : "Switch to Miao Native"}
                        </button>
                      </div>

                      <For each={acpSession().turns}>
                        {(turn) => (
                          <div class="flex flex-col gap-3">
                            <div class="flex justify-end">
                              <div class="flex max-w-[85%] flex-col gap-2 rounded-2xl border border-v2-border-border-muted/70 bg-v2-background-bg-layer-01/90 px-4 py-2.5 text-[14px] leading-relaxed text-v2-text-text-base whitespace-pre-wrap break-words">
                                <Show when={(turn.attachments?.length ?? 0) > 0}>
                                  <div class="flex flex-wrap gap-2">
                                    <For each={turn.attachments ?? []}>
                                      {(att) => (
                                        <Show
                                          when={att.previewUrl}
                                          fallback={
                                            <span class="inline-flex items-center gap-1 rounded-lg border border-v2-border-border-muted bg-v2-background-bg-base px-2 py-1 text-[11.5px] text-v2-text-text-muted">
                                              <PaperclipIcon class="size-3 shrink-0" />
                                              <span class="max-w-[180px] truncate">{att.name}</span>
                                            </span>
                                          }
                                        >
                                          {(src) => (
                                            <img
                                              src={src()}
                                              alt={att.name}
                                              class="max-h-48 max-w-[260px] rounded-xl border border-v2-border-border-muted/70 object-contain"
                                            />
                                          )}
                                        </Show>
                                      )}
                                    </For>
                                  </div>
                                </Show>
                                <Show when={turn.prompt.length > 0}>
                                  <div>{turn.prompt}</div>
                                </Show>
                              </div>
                            </div>
                            <div class="flex flex-col gap-2">
                              <Show when={turn.toolCalls.length > 0}>
                                <div class="flex flex-col gap-1 rounded-xl border border-v2-border-border-muted/70 bg-v2-background-bg-base/70 px-3 py-2">
                                  <div class="text-[10.5px] font-medium text-v2-text-text-faint">
                                    {desktop.isZh() ? `工具调用 (${turn.toolCalls.length})` : `Tool Calls (${turn.toolCalls.length})`}
                                  </div>
                                  <For each={turn.toolCalls}>
                                    {(tc) => (
                                      <div class="flex items-center justify-between gap-2 text-[11.5px]">
                                        <span class="min-w-0 flex-1 truncate font-mono text-v2-text-text-base">{tc.title}</span>
                                        <span class="shrink-0 rounded-md bg-v2-background-bg-layer-01 px-1.5 py-0.5 font-mono text-[10px] text-v2-text-text-muted">
                                          {tc.status}
                                        </span>
                                      </div>
                                    )}
                                  </For>
                                </div>
                              </Show>
                              <Show when={turn.violations.length > 0}>
                                <div class="miao-rust-surface rounded-xl border px-3 py-2 text-[11.5px]">
                                  <For each={turn.violations}>
                                    {(v) => (
                                      <div>
                                        <strong>{v.action}:</strong> {v.reason}
                                      </div>
                                    )}
                                  </For>
                                </div>
                              </Show>
                              <Show
                                when={turn.text.trim().length > 0}
                                fallback={
                                  <Show when={turn.state === "running"}>
                                    <div class="inline-flex items-center gap-2 text-12-regular text-v2-text-text-faint">
                                      <span class="size-2 animate-pulse rounded-full miao-accent-bg" />
                                      <span>{desktop.isZh() ? `${acpSession().agentLabel} 正在运行…` : `${acpSession().agentLabel} is running…`}</span>
                                    </div>
                                  </Show>
                                }
                              >
                                <div class="miao-prose text-[14.5px] leading-relaxed text-v2-text-text-base">
                                  <Markdown text={turn.text} />
                                </div>
                              </Show>
                              <Show when={turn.error}>
                                {(err) => (
                                  <div class="miao-rust-surface rounded-xl border px-3 py-2 text-[11.5px] break-words">
                                    {err()}
                                  </div>
                                )}
                              </Show>
                              <Show when={turn.state !== "running" && (turn.model || turn.usage)}>
                                <div class="flex flex-wrap items-center gap-1.5 pt-0.5 font-mono text-[10.5px] text-v2-text-text-faint">
                                  <Show when={turn.model}>
                                    {(m) => (
                                      <span class="rounded-md bg-v2-background-bg-layer-01 px-1.5 py-0.5">
                                        {resolveAcpModelLabel(m(), activeAcpModelInfo().choices) ?? m()}
                                        {turn.thoughtLevel ? ` · ${turn.thoughtLevel}` : ""}
                                      </span>
                                    )}
                                  </Show>
                                  <Show when={turn.usage && turn.usage.total_tokens > 0}>
                                    <span>
                                      {turn.usage!.input_tokens.toLocaleString()} in · {turn.usage!.output_tokens.toLocaleString()} out
                                      {(turn.usage!.thought_tokens ?? 0) > 0
                                        ? ` · ${turn.usage!.thought_tokens!.toLocaleString()} think`
                                        : ""}
                                    </span>
                                  </Show>
                                </div>
                              </Show>
                            </div>
                          </div>
                        )}
                      </For>
                    </div>
                  )}
                </Show>
              </div>
            </div>

            {/* Error Banner */}
            <Show when={error()}>
              {(message) => (
                <div class="miao-rust-surface mx-6 mb-2 flex flex-wrap items-center gap-2 rounded-xl border px-3 py-2 text-11-regular">
                  <span class="min-w-0 flex-1 break-words" role="alert">
                    {message()}
                  </span>
                  <Show when={isQuotaExhaustedMessage(message())}>
                    <div class="flex shrink-0 items-center gap-1.5">
                      <button
                        type="button"
                        class="miao-press rounded-lg border border-current/25 px-2 py-0.5 text-[10.5px] font-medium hover:bg-black/5"
                        onClick={() => setProvidersOpen(true)}
                      >
                        {desktop.t("wallet.switchAccount")}
                      </button>
                      <button
                        type="button"
                        class="miao-press rounded-lg miao-accent-bg px-2.5 py-0.5 text-[10.5px] font-medium text-white hover:opacity-90"
                        onClick={() =>
                          props.onOpenExternal?.(
                            miaoWallet()?.topup_url || "https://miao.biz/zh/account/topup/",
                          )
                        }
                      >
                        {desktop.t("wallet.topupNow")}
                      </button>
                    </div>
                  </Show>
                  <button
                    type="button"
                    class="shrink-0 opacity-70 hover:opacity-100"
                    aria-label={language.t("desktop.surface.action.close")}
                    onClick={() => setError(undefined)}
                  >
                    <Icon name="xmark-small" size="small" />
                  </button>
                </div>
              )}
            </Show>

            {/* Bottom Composer Dock */}
            <div class="shrink-0 px-6 pb-3.5 pt-1.5">
              {/* Pending Steer / Queue Strip */}
              <Show when={pendingQueue().length > 0}>
                <div class="mx-auto mb-2 flex w-full max-w-[720px] flex-col gap-1.5 rounded-2xl border border-v2-border-border-muted/80 bg-v2-background-bg-deep/85 p-2.5">
                  <div class="flex items-center justify-between px-1">
                    <span class="miao-kicker text-v2-text-text-faint">
                      {desktop.t("composer.pendingQueue", { count: pendingQueue().length })}
                    </span>
                  </div>
                  <For each={pendingQueue()}>
                    {(item) => {
                      const isEditing = () => editingInput()?.id === item.id
                      return (
                        <div class="flex items-center gap-2 rounded-xl border border-v2-border-border-muted/70 bg-v2-background-bg-base px-2.5 py-1.5 text-11-regular">
                          <span
                            class="shrink-0 rounded-md px-1.5 py-0.5 text-[10px] font-medium"
                            classList={{
                              "miao-accent-pill": item.delivery === "steer",
                              "bg-v2-background-bg-layer-02 text-v2-text-text-muted": item.delivery !== "steer",
                            }}
                          >
                            {item.delivery === "queue" ? desktop.t("composer.queue") : desktop.t("composer.steer")}
                          </span>
                          <Show
                            when={isEditing()}
                            fallback={
                              <>
                                <span class="min-w-0 flex-1 truncate text-v2-text-text-base" title={item.prompt}>
                                  {item.prompt}
                                </span>
                                <button
                                  type="button"
                                  disabled={queueBusy()}
                                  class="miao-press shrink-0 rounded-md px-1.5 py-0.5 text-[10.5px] text-v2-text-text-muted hover:bg-v2-background-bg-layer-01 hover:text-v2-text-text-base"
                                  onClick={() => setEditingInput({ id: item.id, text: item.prompt })}
                                >
                                  {desktop.t("composer.editPending")}
                                </button>
                                <button
                                  type="button"
                                  disabled={queueBusy()}
                                  class="miao-press inline-flex size-5 shrink-0 items-center justify-center rounded-md text-v2-text-text-faint hover:bg-v2-background-bg-layer-01 hover:text-v2-text-text-base"
                                  title={desktop.t("composer.cancelPending")}
                                  onClick={() => void cancelPendingInput(item.id)}
                                >
                                  <XIcon class="size-3" />
                                </button>
                              </>
                            }
                          >
                            <input
                              type="text"
                              class="min-w-0 flex-1 rounded-lg border border-v2-border-border-strong bg-v2-background-bg-deep px-2 py-0.5 text-11-regular outline-none"
                              value={editingInput()?.text ?? ""}
                              onInput={(event) => {
                                const text = event.currentTarget.value
                                setEditingInput((prev) => (prev ? { ...prev, text } : prev))
                              }}
                              onKeyDown={(event) => {
                                if (event.key === "Enter") {
                                  event.preventDefault()
                                  void saveEditedInput()
                                } else if (event.key === "Escape") {
                                  setEditingInput(undefined)
                                }
                              }}
                            />
                            <button
                              type="button"
                              disabled={queueBusy() || !(editingInput()?.text.trim())}
                              class="miao-press shrink-0 rounded-md miao-accent-bg px-2 py-0.5 text-[10.5px] font-medium text-white disabled:opacity-40"
                              onClick={() => void saveEditedInput()}
                            >
                              {desktop.t("composer.savePending")}
                            </button>
                            <button
                              type="button"
                              class="miao-press shrink-0 rounded-md px-1.5 py-0.5 text-[10.5px] text-v2-text-text-muted hover:bg-v2-background-bg-layer-01"
                              onClick={() => setEditingInput(undefined)}
                            >
                              {desktop.t("composer.cancelPending")}
                            </button>
                          </Show>
                        </div>
                      )
                    }}
                  </For>
                </div>
              </Show>
              <Show when={parentReturnSession() && parentReturnSession()?.id !== selected() ? parentReturnSession() : undefined}>
                {(parent) => (
                  <div class="mx-auto mb-2 flex w-full max-w-[720px] items-center justify-between gap-2 rounded-2xl border border-v2-border-border-muted bg-v2-background-bg-base px-3.5 py-2 text-11-regular">
                    <span class="truncate text-v2-text-text-muted">{desktop.t("subagent.viewingBanner")}</span>
                    <button
                      type="button"
                      class="miao-press shrink-0 rounded-lg border border-v2-border-border-muted px-2.5 py-1 text-[11px] font-medium text-v2-text-text-base hover:bg-v2-background-bg-layer-01"
                      onClick={() => {
                        const target = parent()
                        setParentReturnSession(undefined)
                        void open(target, { skipWorkspaceSync: true })
                      }}
                    >
                      ← {desktop.t("subagent.backToParent", { title: parent().title || parent().id })}
                    </button>
                  </div>
                )}
              </Show>
              <Show when={activeRecoveryKey() && activeRecoveryKey() !== dismissedRecoveryKey()}>
                <div class="mx-auto mb-2 flex w-full max-w-[720px] flex-wrap items-center justify-between gap-2 rounded-2xl border border-v2-border-border-strong/70 bg-v2-background-bg-base px-3.5 py-2 text-11-regular">
                  <div class="min-w-0 flex-1">
                    <div class="flex items-center gap-1.5 font-medium text-v2-text-text-base">
                      <span
                        class="inline-block size-2 shrink-0 rounded-full"
                        style={{ background: "#f59e0b" }}
                      />
                      <span>
                        {goalState().unresolvedRecoveries.length > 0
                          ? desktop.t("resume.bannerRecoveries", { count: goalState().unresolvedRecoveries.length })
                          : desktop.t("resume.bannerTitle")}
                      </span>
                    </div>
                    <Show when={goalState().interruptedReason || goalState().objective}>
                      <div class="mt-0.5 truncate text-[11px] text-v2-text-text-faint">
                        {goalState().interruptedReason || goalState().objective}
                      </div>
                    </Show>
                  </div>
                  <div class="flex shrink-0 items-center gap-1.5">
                    <button
                      type="button"
                      disabled={busy()}
                      class="miao-press rounded-lg miao-accent-bg px-2.5 py-1 text-[11px] font-medium text-white hover:opacity-90 disabled:opacity-45"
                      onClick={() => void handleResumeInterrupted()}
                    >
                      {goalState().unresolvedRecoveries.length > 0
                        ? desktop.t("resume.retryTool")
                        : desktop.t("resume.resumeNow")}
                    </button>
                    <button
                      type="button"
                      class="miao-press rounded-lg border border-v2-border-border-muted px-2 py-1 text-[11px] text-v2-text-text-muted hover:bg-v2-background-bg-layer-01"
                      onClick={() => setDismissedRecoveryKey(activeRecoveryKey())}
                    >
                      {desktop.t("resume.dismiss")}
                    </button>
                  </div>
                </div>
              </Show>
              <div class="miao-composer-shell relative mx-auto flex w-full max-w-[720px] flex-col rounded-2xl border border-v2-border-border-muted/90 bg-v2-background-bg-base focus-within:border-v2-border-border-strong">
                {/* Slash Command Autocomplete */}
                <Show when={slashSuggestions().length > 0}>
                  <div class="miao-menu-enter miao-modal-card absolute bottom-full left-0 right-0 z-20 mb-2 overflow-hidden rounded-2xl border border-v2-border-border-muted bg-v2-background-bg-base p-1.5">
                    <For each={slashSuggestions()}>
                      {(cmd) => (
                        <button
                          type="button"
                          class="flex w-full items-center justify-between rounded-lg px-3 py-1.5 text-left text-12-regular hover:bg-v2-background-bg-layer-01"
                          onClick={() => {
                            setDraft(cmd.name)
                            void submit(cmd.name)
                          }}
                        >
                          <span class="font-mono font-medium text-v2-text-text-base">{cmd.name}</span>
                          <span class="text-11-regular text-v2-text-text-faint">
                            {desktop.isZh() ? cmd.descZh : cmd.descEn}
                          </span>
                        </button>
                      )}
                    </For>
                  </div>
                </Show>

                {/* @ Context Mention Autocomplete */}
                <Show when={mentionSuggestions().length > 0}>
                  <div class="miao-menu-enter miao-modal-card absolute bottom-full left-0 right-0 z-20 mb-2 max-h-60 overflow-y-auto rounded-2xl border border-v2-border-border-muted bg-v2-background-bg-base p-1.5">
                    <div class="px-2.5 py-1 text-[10px] font-medium uppercase tracking-wide text-v2-text-text-faint">
                      {desktop.t("composer.mentionTitle")}
                    </div>
                    <For each={mentionSuggestions()}>
                      {(item, idx) => (
                        <button
                          type="button"
                          class="flex w-full items-center justify-between gap-2 rounded-lg px-2.5 py-1.5 text-left text-12-regular transition-colors"
                          classList={{
                            "bg-v2-background-bg-layer-02 text-v2-text-text-base": idx() === mentionIndex(),
                            "hover:bg-v2-background-bg-layer-01 text-v2-text-text-muted": idx() !== mentionIndex(),
                          }}
                          onMouseEnter={() => setMentionIndex(idx())}
                          onMouseDown={(event) => {
                            event.preventDefault()
                            pickMention(item)
                          }}
                        >
                          <span class="flex min-w-0 items-center gap-2">
                            <Show
                              when={item.kind === "file"}
                              fallback={
                                item.kind === "changes" ? (
                                  <GitBranchIcon class="size-3.5 shrink-0 miao-accent-text" />
                                ) : (
                                  <LayersIcon class="size-3.5 shrink-0 miao-accent-text" />
                                )
                              }
                            >
                              <FileCodeIcon class="size-3.5 shrink-0 text-v2-text-text-muted" />
                            </Show>
                            <span class="truncate font-mono text-12-medium text-v2-text-text-base">{item.label}</span>
                          </span>
                          <span class="max-w-[55%] shrink-0 truncate font-mono text-[10.5px] text-v2-text-text-faint">
                            {item.kind === "changes"
                              ? desktop.t("composer.mentionChanges", { count: item.detail ?? "0" })
                              : item.kind === "artifacts"
                                ? desktop.t("composer.mentionArtifacts", { count: item.detail ?? "0" })
                                : (item.detail ?? "")}
                          </span>
                        </button>
                      )}
                    </For>
                  </div>
                </Show>

                {/* Pending Context Mentions & Attachments Strip */}
                <Show when={mentions().length > 0 || attached().length > 0}>
                  <div class="flex flex-wrap gap-1.5 px-3.5 pt-2.5">
                    <For each={mentions()}>
                      {(item) => (
                        <span class="miao-accent-pill inline-flex max-w-[240px] items-center gap-1 rounded-lg px-2 py-0.5 font-mono text-[11px]">
                          <Show when={item.kind === "file"} fallback={<GitBranchIcon class="size-3 shrink-0" />}>
                            <FileCodeIcon class="size-3 shrink-0" />
                          </Show>
                          <span class="truncate" title={item.path ?? item.label}>
                            {item.kind === "file" ? `@${item.label}` : item.label}
                          </span>
                          <button
                            type="button"
                            class="ml-0.5 opacity-70 hover:opacity-100"
                            onClick={() => setMentions((prev) => prev.filter((m) => m.id !== item.id))}
                          >
                            ×
                          </button>
                        </span>
                      )}
                    </For>
                    <For each={attached()}>
                      {(item, idx) => (
                        <div class="flex items-center gap-1.5 rounded-lg border border-v2-border-border-muted bg-v2-background-bg-base px-2 py-1 text-11-regular">
                          <Show when={item.mime.startsWith("image/") && item.data}>
                            <img
                              src={`data:${item.mime};base64,${item.data}`}
                              alt={item.name}
                              class="size-6 rounded object-cover"
                            />
                          </Show>
                          <span class="max-w-[140px] truncate">{item.name}</span>
                          <Show when={item.inlineText}>
                            <span class="font-mono text-[10px] text-v2-text-text-faint">
                              {formatByteSize(item.size ?? item.inlineText!.length)}
                            </span>
                            <button
                              type="button"
                              class="miao-press rounded bg-v2-background-bg-layer-01 px-1.5 py-0.5 text-[10px] font-medium text-v2-text-text-muted hover:text-v2-text-text-base"
                              onClick={() => inlineAttachmentText(idx())}
                            >
                              {desktop.t("composer.inlinePaste")}
                            </button>
                          </Show>
                          <button
                            type="button"
                            class="text-v2-text-text-faint hover:text-v2-text-text-base"
                            onClick={() => setAttached((prev) => prev.filter((_, i) => i !== idx()))}
                          >
                            ×
                          </button>
                        </div>
                      )}
                    </For>
                  </div>
                </Show>

                <textarea
                  ref={composer}
                  class="max-h-44 min-h-10 w-full resize-none bg-transparent px-3.5 pt-2.5 text-[15px] leading-relaxed outline-none placeholder:text-v2-text-text-faint"
                  placeholder={desktop.t("composer.placeholder")}
                  value={draft()}
                  rows={1}
                  onInput={(event) => {
                    composerIme.onInput(event.isComposing)
                    setMentionDismissed(undefined)
                    setDraft(event.currentTarget.value)
                    setCursorPos(event.currentTarget.selectionStart ?? event.currentTarget.value.length)
                  }}
                  onClick={(event) => setCursorPos(event.currentTarget.selectionStart ?? event.currentTarget.value.length)}
                  onKeyUp={(event) => setCursorPos(event.currentTarget.selectionStart ?? event.currentTarget.value.length)}
                  onCompositionStart={composerIme.onCompositionStart}
                  onCompositionUpdate={composerIme.onCompositionUpdate}
                  onCompositionEnd={(event) => {
                    composerIme.onCompositionEnd()
                    setDraft(event.currentTarget.value)
                    setCursorPos(event.currentTarget.selectionStart ?? event.currentTarget.value.length)
                  }}
                  onBlur={composerIme.onBlur}
                  onPaste={(event) => {
                    if (event.clipboardData?.files.length) {
                      event.preventDefault()
                      void attach(event.clipboardData.files)
                      return
                    }
                    const pasted = event.clipboardData?.getData("text/plain") ?? ""
                    if (shouldConvertPasteToBlob(pasted)) {
                      event.preventDefault()
                      void handleLargeTextPaste(pasted)
                    }
                  }}
                  onKeyDown={(event) => {
                    if (composerIme.isImeComposing(event)) return
                    if (handleMentionKeyDown(event, event.currentTarget)) return
                    if (event.key === "Escape") {
                      event.preventDefault()
                      if (isAcpRunning()) {
                        void cancelActiveAcpRun()
                        return
                      }
                      const sessionID = selected()
                      if (sessionID && view().running) void reader.cancel(sessionID).catch(fail)
                      return
                    }
                    if (event.key === "Enter") {
                      if (event.shiftKey) return
                      if (event.altKey) {
                        event.preventDefault()
                        insertNewlineAtCursor(event.currentTarget)
                        return
                      }
                      event.preventDefault()
                      const live = event.currentTarget.value
                      if (live !== draft()) setDraft(live)
                      void submit(live)
                    }
                  }}
                />

                <div class="flex items-center justify-between gap-2 px-3 pb-2.5 pt-1">
                  <div class="flex min-w-0 flex-wrap items-center gap-1">
                    <button
                      type="button"
                      class="inline-flex size-7 items-center justify-center rounded-md text-v2-text-text-muted transition-colors hover:bg-v2-background-bg-layer-01 hover:text-v2-text-text-base"
                      title={desktop.t("composer.attach")}
                      onClick={() => void openAttachmentPicker()}
                    >
                      <PaperclipIcon class="size-3.5" />
                    </button>
                    <button
                      type="button"
                      class="inline-flex size-7 items-center justify-center rounded-md font-mono text-[13px] font-semibold text-v2-text-text-muted transition-colors hover:bg-v2-background-bg-layer-01 hover:text-v2-text-text-base"
                      title={desktop.t("composer.mention")}
                      onClick={triggerMentionInsert}
                    >
                      @
                    </button>
                    <button
                      type="button"
                      class="inline-flex size-7 items-center justify-center rounded-md transition-colors"
                      classList={{
                        "bg-rose-500/15 text-rose-600 dark:text-rose-400 animate-pulse": voiceListening(),
                        "text-v2-text-text-muted hover:bg-v2-background-bg-layer-01 hover:text-v2-text-text-base": !voiceListening(),
                      }}
                      title={voiceListening() ? desktop.t("voice.stop") : desktop.t("voice.start")}
                      onClick={toggleVoiceInput}
                    >
                      <MicIcon class="size-3.5" />
                    </button>
                    <Show when={voiceListening() || voiceInterim()}>
                      <span class="max-w-[140px] truncate rounded-md bg-rose-500/10 px-1.5 py-0.5 text-[10.5px] text-rose-600 dark:text-rose-300">
                        {voiceInterim() || desktop.t("voice.listening")}
                      </span>
                    </Show>

                    <Show
                      when={activeAcpSession()}
                      fallback={
                        <Show
                          when={catalog().length > 0 || modelHistory().length > 0}
                          fallback={
                            <button
                              type="button"
                              class="miao-press miao-accent-pill inline-flex h-7 items-center gap-1.5 rounded-lg px-2.5 text-11-medium hover:opacity-90"
                              onClick={() => setProvidersOpen(true)}
                            >
                              <KeyIcon class="size-3 shrink-0" />
                              <span>{desktop.t("providers.configureCta")}</span>
                            </button>
                          }
                        >
                          <button
                            type="button"
                            class="miao-press inline-flex h-7 max-w-[220px] items-center gap-1.5 rounded-lg border border-v2-border-border-muted/70 bg-v2-background-bg-deep/60 px-2.5 text-11-medium text-v2-text-text-base hover:border-v2-border-border-strong hover:bg-v2-background-bg-layer-01"
                            onClick={() => setModelPickerOpen(true)}
                          >
                            <ProviderIcon provider={activeProvider()} model={activeModelLabel()} class="size-3.5 shrink-0 miao-accent-text" />
                            <span class="truncate">{activeModelLabel()}</span>
                            <ChevronDownIcon class="size-3 shrink-0 text-v2-text-text-faint" />
                          </button>
                        </Show>
                      }
                    >
                      {(acpSession) => (
                        <>
                          <div class="relative">
                            <button
                              type="button"
                              class="miao-press miao-accent-pill inline-flex h-7 max-w-[180px] items-center gap-1.5 rounded-lg border miao-accent-border px-2.5 text-11-medium"
                              title={desktop.isZh() ? "切换执行引擎或外部 ACP 代理" : "Switch execution host or External ACP Agent"}
                              onClick={() => setAcpMenuOpen((v) => !v)}
                            >
                              <TerminalIcon class="size-3 shrink-0" />
                              <span class="truncate">{acpSession().agentLabel}</span>
                              <ChevronDownIcon class="size-2.5 shrink-0 opacity-70" />
                            </button>
                            <Show when={acpMenuOpen()}>
                              <div class="fixed inset-0 z-30" onClick={() => setAcpMenuOpen(false)} />
                              <div class="miao-popover-enter absolute bottom-full left-0 z-40 mb-1.5 w-72 rounded-2xl border border-v2-border-border-muted bg-v2-background-bg-base p-1.5 shadow-xl">
                                <div class="px-2 py-1 text-[10px] font-medium text-v2-text-text-faint">
                                  {desktop.isZh() ? "切换执行引擎 · 官方本地 CLI (ACP)" : "Execution Host · Official Local CLI (ACP)"}
                                </div>
                                <button
                                  type="button"
                                  class="flex w-full items-center justify-between gap-2 rounded-xl px-2.5 py-1.5 text-left text-11-medium hover:bg-v2-background-bg-layer-01"
                                  onClick={() => {
                                    setAcpMenuOpen(false)
                                    startNewDraft()
                                  }}
                                >
                                  <span>{desktop.isZh() ? "新建 Miao 原生对话" : "New Miao Native Chat"}</span>
                                </button>
                                <div class="my-1 border-t border-v2-border-border-muted/60" />
                                <For each={acpAgents()}>
                                  {(agent) => (
                                    <button
                                      type="button"
                                      disabled={!agent.available}
                                      class="flex w-full items-start justify-between gap-2 rounded-xl px-2.5 py-1.5 text-left hover:bg-v2-background-bg-layer-01 disabled:cursor-not-allowed disabled:opacity-45"
                                      classList={{ "bg-v2-background-bg-layer-01/70": acpSession().agentId === agent.id }}
                                      onClick={() => startAcpChat(agent.id)}
                                    >
                                      <span class="min-w-0 flex-1">
                                        <span class="flex items-center gap-1.5 text-11-medium text-v2-text-text-base">
                                          <span class="truncate">{agent.label}</span>
                                          <span
                                            class="shrink-0 rounded-full px-1.5 py-0.5 text-[9.5px]"
                                            classList={{
                                              "miao-accent-pill": agent.available,
                                              "bg-v2-background-bg-layer-02 text-v2-text-text-faint": !agent.available,
                                            }}
                                          >
                                            {agent.available
                                              ? desktop.isZh()
                                                ? "本机就绪"
                                                : "Ready"
                                              : desktop.isZh()
                                                ? "未安装"
                                                : "Not installed"}
                                          </span>
                                        </span>
                                      </span>
                                      <Show when={acpSession().agentId === agent.id}>
                                        <CheckCircleIcon class="mt-0.5 size-3 shrink-0 miao-accent-text" />
                                      </Show>
                                    </button>
                                  )}
                                </For>
                              </div>
                            </Show>
                          </div>
                          {renderAcpModelAndThoughtPickers()}
                        </>
                      )}
                    </Show>

                    <Show when={!activeAcpSession() && (catalog().length > 0 || modelHistory().length > 0)}>
                      <div class="relative">
                        <button
                          type="button"
                          class="miao-press inline-flex h-7 items-center gap-1 rounded-lg border px-2 text-11-medium transition-colors"
                          classList={{
                            "miao-accent-border miao-accent-pill": handoffMenuOpen(),
                            "border-v2-border-border-muted/70 bg-v2-background-bg-deep/60 text-v2-text-text-muted hover:border-v2-border-border-strong hover:text-v2-text-text-base": !handoffMenuOpen(),
                          }}
                          title={desktop.t("handoff.title")}
                          onClick={() => {
                            if (!handoffMenuOpen()) {
                              setHandoffTargetMode(mode() === "plan" ? "build" : "build")
                            }
                            setHandoffMenuOpen((v) => !v)
                          }}
                        >
                          <RepeatIcon class="size-3 shrink-0 miao-accent-text" />
                          <span>{desktop.t("handoff.button")}</span>
                        </button>
                        <Show when={handoffMenuOpen()}>
                          <div class="fixed inset-0 z-30" onClick={() => setHandoffMenuOpen(false)} />
                          <div class="miao-popover-enter absolute bottom-full left-0 z-40 mb-1.5 w-80 rounded-2xl border border-v2-border-border-muted bg-v2-background-bg-base p-2 shadow-xl">
                            <div class="flex items-start justify-between gap-2 px-1.5 pb-1.5">
                              <div class="min-w-0">
                                <div class="text-11-medium text-v2-text-text-base">{desktop.t("handoff.title")}</div>
                                <div class="text-[10.5px] text-v2-text-text-faint">{desktop.t("handoff.subtitle")}</div>
                              </div>
                              <div class="inline-flex shrink-0 items-center rounded-lg border border-v2-border-border-muted/70 bg-v2-background-bg-deep p-0.5 text-[10.5px]">
                                <button
                                  type="button"
                                  class="rounded-md px-1.5 py-0.5 font-medium"
                                  classList={{
                                    "miao-accent-pill": handoffTargetMode() === "build",
                                    "text-v2-text-text-faint hover:text-v2-text-text-base": handoffTargetMode() !== "build",
                                  }}
                                  onClick={() => setHandoffTargetMode("build")}
                                >
                                  {desktop.t("handoff.modeBuild")}
                                </button>
                                <button
                                  type="button"
                                  class="rounded-md px-1.5 py-0.5 font-medium"
                                  classList={{
                                    "miao-accent-pill": handoffTargetMode() === "plan",
                                    "text-v2-text-text-faint hover:text-v2-text-text-base": handoffTargetMode() !== "plan",
                                  }}
                                  onClick={() => setHandoffTargetMode("plan")}
                                >
                                  {desktop.t("handoff.modePlan")}
                                </button>
                              </div>
                            </div>
                            <Show
                              when={handoffCandidates().length > 0}
                              fallback={
                                <div class="rounded-xl bg-v2-background-bg-deep/70 px-2.5 py-2 text-[11px] text-v2-text-text-faint">
                                  {desktop.t("handoff.empty")}
                                </div>
                              }
                            >
                              <div class="flex flex-col gap-1">
                                <For each={handoffCandidates()}>
                                  {(candidate) => (
                                    <div class="flex items-center justify-between gap-1.5 rounded-xl border border-v2-border-border-muted/60 bg-v2-background-bg-deep/45 px-2 py-1.5 hover:border-v2-border-border-strong">
                                      <div class="flex min-w-0 flex-1 items-center gap-1.5">
                                        <ProviderIcon
                                          provider={candidate.provider}
                                          model={candidate.model}
                                          class="size-3.5 shrink-0 miao-accent-text"
                                        />
                                        <div class="min-w-0 flex-1">
                                          <div class="truncate font-mono text-[11px] text-v2-text-text-base" title={candidate.label}>
                                            {candidate.model}
                                          </div>
                                          <div class="text-[10px] text-v2-text-text-faint">
                                            {candidate.tier === "reasoning"
                                              ? desktop.t("handoff.tierReasoning")
                                              : candidate.tier === "fast"
                                                ? desktop.t("handoff.tierFast")
                                                : desktop.t("handoff.tierStandard")}
                                            {candidate.provider ? ` · ${candidate.provider}` : ""}
                                          </div>
                                        </div>
                                      </div>
                                      <div class="flex shrink-0 items-center gap-1">
                                        <button
                                          type="button"
                                          class="miao-press rounded-md border border-v2-border-border-muted px-1.5 py-0.5 text-[10px] text-v2-text-text-muted hover:bg-v2-background-bg-layer-01"
                                          onClick={() => void executeModelHandoff(candidate, false)}
                                        >
                                          {desktop.t("handoff.switchOnly")}
                                        </button>
                                        <button
                                          type="button"
                                          disabled={busy()}
                                          class="miao-press rounded-md miao-accent-bg px-2 py-0.5 text-[10px] font-medium text-white hover:opacity-90 disabled:opacity-45"
                                          onClick={() => void executeModelHandoff(candidate, true)}
                                        >
                                          {desktop.t("handoff.switchAndRun")}
                                        </button>
                                      </div>
                                    </div>
                                  )}
                                </For>
                              </div>
                            </Show>
                          </div>
                        </Show>
                      </div>
                    </Show>

                    <Show when={!activeAcpSession() && activeModelVariants().length > 0}>
                      <div class="relative">
                        <button
                          type="button"
                          class="miao-press inline-flex h-7 items-center gap-1 rounded-lg border px-2 text-11-medium transition-colors"
                          classList={{
                            "miao-accent-border miao-accent-pill": Boolean(selectedVariant()),
                            "border-v2-border-border-muted/70 bg-v2-background-bg-deep/60 text-v2-text-text-muted hover:border-v2-border-border-strong hover:text-v2-text-text-base": !selectedVariant(),
                          }}
                          title={`${desktop.t("composer.effort")}: ${activeModelVariants().join(" / ")}`}
                          onClick={() => setEffortMenuOpen((v) => !v)}
                        >
                          <BrainIcon class="size-3 shrink-0 opacity-85" />
                          <span>{formatEffortLabel(selectedVariant())}</span>
                          <ChevronDownIcon class="size-2.5 shrink-0 opacity-65" />
                        </button>
                        <Show when={effortMenuOpen()}>
                          <div class="fixed inset-0 z-30" onClick={() => setEffortMenuOpen(false)} />
                          <div class="miao-popover-enter absolute bottom-full left-0 z-40 mb-1.5 min-w-[144px] rounded-xl border border-v2-border-border-muted bg-v2-background-bg-base p-1 shadow-xl">
                            <div class="px-2 py-1 text-[10px] font-medium text-v2-text-text-faint">
                              {desktop.t("composer.effort")}
                            </div>
                            <button
                              type="button"
                              class="flex w-full items-center justify-between gap-2 rounded-lg px-2.5 py-1.5 text-left text-11-medium hover:bg-v2-background-bg-layer-01"
                              classList={{
                                "miao-accent-text bg-v2-background-bg-layer-01/70": !selectedVariant(),
                                "text-v2-text-text-base": Boolean(selectedVariant()),
                              }}
                              onClick={() => void selectVariant(undefined)}
                            >
                              <span>{desktop.t("composer.effortDefault")}</span>
                              <Show when={!selectedVariant()}>
                                <CheckCircleIcon class="size-3 shrink-0 miao-accent-text" />
                              </Show>
                            </button>
                            <For each={activeModelVariants()}>
                              {(variant) => (
                                <button
                                  type="button"
                                  class="flex w-full items-center justify-between gap-2 rounded-lg px-2.5 py-1.5 text-left text-11-medium hover:bg-v2-background-bg-layer-01"
                                  classList={{
                                    "miao-accent-text bg-v2-background-bg-layer-01/70": selectedVariant() === variant,
                                    "text-v2-text-text-base": selectedVariant() !== variant,
                                  }}
                                  onClick={() => void selectVariant(variant)}
                                >
                                  <span>{formatEffortLabel(variant)}</span>
                                  <Show when={selectedVariant() === variant}>
                                    <CheckCircleIcon class="size-3 shrink-0 miao-accent-text" />
                                  </Show>
                                </button>
                              )}
                            </For>
                          </div>
                        </Show>
                      </div>
                    </Show>

                    <Show when={view().running}>
                      <div class="inline-flex h-7 items-center rounded-lg border border-v2-border-border-muted/70 bg-v2-background-bg-deep/60 p-0.5 text-[11px]">
                        <button
                          type="button"
                          class="miao-press rounded-md px-2 py-0.5 font-medium"
                          classList={{
                            "miao-accent-pill": deliveryMode() === "steer",
                            "text-v2-text-text-faint hover:text-v2-text-text-base": deliveryMode() !== "steer",
                          }}
                          onClick={() => setDeliveryMode("steer")}
                        >
                          {desktop.t("composer.steer")}
                        </button>
                        <button
                          type="button"
                          class="miao-press rounded-md px-2 py-0.5 font-medium"
                          classList={{
                            "bg-v2-background-bg-base text-v2-text-text-base shadow-xs": deliveryMode() === "queue",
                            "text-v2-text-text-faint hover:text-v2-text-text-base": deliveryMode() !== "queue",
                          }}
                          onClick={() => setDeliveryMode("queue")}
                        >
                          {desktop.t("composer.queue")}
                        </button>
                      </div>
                    </Show>

                    <div class="relative">
                      <button
                        type="button"
                        class="miao-press inline-flex h-7 items-center gap-1 rounded-lg border px-2 text-11-medium transition-colors"
                        classList={{
                          "border-emerald-500/40 bg-emerald-500/10 text-emerald-700 dark:text-emerald-300": activeGuardrail() === "assist",
                          "miao-accent-border miao-accent-pill": activeGuardrail() === "full",
                          "border-v2-border-border-muted/70 bg-v2-background-bg-deep/60 text-v2-text-text-muted hover:border-v2-border-border-strong hover:text-v2-text-text-base":
                            activeGuardrail() !== "full" && activeGuardrail() !== "assist",
                        }}
                        title={desktop.t("guardrail.title")}
                        onClick={() => setGuardrailMenuOpen((v) => !v)}
                      >
                        <Show when={activeGuardrail() === "plan"}>
                          <CompassIcon class="size-3 shrink-0 opacity-85" />
                        </Show>
                        <Show when={activeGuardrail() === "ask" || activeGuardrail() === "assist"}>
                          <ShieldIcon class="size-3 shrink-0 opacity-85" />
                        </Show>
                        <Show when={activeGuardrail() === "full"}>
                          <WrenchIcon class="size-3 shrink-0 opacity-90" />
                        </Show>
                        <span>{guardrailLabel(activeGuardrail())}</span>
                        <ChevronDownIcon class="size-2.5 shrink-0 opacity-65" />
                      </button>
                      <Show when={guardrailMenuOpen()}>
                        <div class="fixed inset-0 z-30" onClick={() => setGuardrailMenuOpen(false)} />
                        <div class="miao-popover-enter absolute bottom-full left-0 z-40 mb-1.5 w-64 rounded-xl border border-v2-border-border-muted bg-v2-background-bg-base p-1 shadow-xl">
                          <div class="px-2 py-1 text-[10px] font-medium text-v2-text-text-faint">
                            {desktop.t("guardrail.title")}
                          </div>
                          {(["ask", "assist", "full", "plan"] as const).map((tier) => (
                            <button
                              type="button"
                              class="flex w-full items-start justify-between gap-2 rounded-lg px-2.5 py-1.5 text-left hover:bg-v2-background-bg-layer-01"
                              classList={{
                                "bg-v2-background-bg-layer-01/70": activeGuardrail() === tier,
                              }}
                              onClick={() => void selectGuardrailTier(tier)}
                            >
                              <span class="min-w-0 flex-1">
                                <span
                                  class="block text-11-medium"
                                  classList={{
                                    "miao-accent-text": activeGuardrail() === tier,
                                    "text-v2-text-text-base": activeGuardrail() !== tier,
                                  }}
                                >
                                  {guardrailLabel(tier)}
                                </span>
                                <span class="block text-[10px] leading-snug text-v2-text-text-faint">
                                  {guardrailDescription(tier)}
                                </span>
                              </span>
                              <Show when={activeGuardrail() === tier}>
                                <CheckCircleIcon class="mt-0.5 size-3 shrink-0 miao-accent-text" />
                              </Show>
                            </button>
                          ))}
                        </div>
                      </Show>
                    </div>

                    <Show when={!activeAcpSession()}>
                      <button
                        type="button"
                        class="hidden h-7 items-center gap-1 rounded-md px-2 text-11-medium text-v2-text-text-faint transition-colors hover:bg-v2-background-bg-layer-01 hover:text-v2-text-text-base disabled:opacity-35 sm:inline-flex"
                        disabled={forking() || view().running}
                        onClick={() => void forkCurrentSession()}
                        title={desktop.t("sidebar.fork")}
                      >
                        <ForkIcon class="size-3" />
                        <span>{desktop.isZh() ? "分支" : "Fork"}</span>
                      </button>

                      <button
                        type="button"
                        class="hidden h-7 items-center gap-1 rounded-md px-2 text-11-medium transition-colors disabled:opacity-35 sm:inline-flex"
                        classList={{
                          "miao-accent-pill": Boolean(activeRace()),
                          "text-v2-text-text-faint hover:bg-v2-background-bg-layer-01 hover:text-v2-text-text-base": !activeRace(),
                        }}
                        disabled={(!activeRace() && (!selected() || view().running)) || !vcsStatus()?.repository}
                        onClick={() => setRaceModalOpen(true)}
                        title={desktop.t("race.title")}
                      >
                        <ZapIcon class="size-3" />
                        <span>{activeRace() ? desktop.t("race.activeButton") : desktop.t("race.button")}</span>
                      </button>
                    </Show>
                  </div>

                  <div class="flex shrink-0 items-center gap-1.5">
                    <Show when={isAcpRunning()}>
                      <button
                        type="button"
                        class="miao-press flex size-8 shrink-0 items-center justify-center rounded-full border miao-accent-border miao-accent-text hover:opacity-85"
                        title={language.t("desktop.surface.action.stop")}
                        onClick={() => void cancelActiveAcpRun()}
                      >
                        <StopIcon class="size-3" />
                      </button>
                    </Show>
                    <Show when={!isAcpRunning() && view().running && hasComposerPayload()}>
                      <button
                        type="button"
                        class="miao-press flex size-8 shrink-0 items-center justify-center rounded-full border border-v2-border-border-muted text-v2-text-text-muted hover:border-v2-border-border-strong hover:text-v2-text-text-base"
                        title={language.t("desktop.surface.action.stop")}
                        onClick={() => {
                          const sessionID = selected()
                          if (sessionID) void reader.cancel(sessionID).catch(fail)
                        }}
                      >
                        <StopIcon class="size-3" />
                      </button>
                    </Show>
                    <button
                      type="button"
                      class="miao-press flex size-8 shrink-0 items-center justify-center rounded-full transition-opacity hover:opacity-85 disabled:opacity-25"
                      classList={{
                        "bg-v2-text-text-base text-v2-background-bg-base": !view().running,
                        "miao-accent-bg text-white": view().running && hasComposerPayload(),
                        "border miao-accent-border miao-accent-text": view().running && !hasComposerPayload(),
                      }}
                      title={
                        view().running && !hasComposerPayload()
                          ? language.t("desktop.surface.action.stop")
                          : view().running
                            ? desktop.t(deliveryMode() === "queue" ? "composer.queue" : "composer.steer")
                            : language.t("desktop.surface.action.send")
                      }
                      disabled={busy() || (!hasComposerPayload() && !view().running)}
                      onClick={() => {
                        const sessionID = selected()
                        if (view().running && !hasComposerPayload()) {
                          if (sessionID) void reader.cancel(sessionID).catch(fail)
                          return
                        }
                        void submit(draft())
                      }}
                    >
                      <Show when={!view().running || hasComposerPayload()} fallback={<StopIcon class="size-3.5" />}>
                        <SendIcon class="size-3.5" />
                      </Show>
                    </button>
                  </div>
                </div>
              </div>
              <div class="pt-1.5 text-center text-10-regular text-v2-text-text-faint">
                {language.t("desktop.surface.disclaimer")}
              </div>
            </div>
          </Show>
          <BrowserPreviewPanel
            open={browserPreviewOpen()}
            sessionId={selected()}
            isRemoteSession={!/^https?:\/\/(127\.0\.0\.1|localhost)(:\d+)?(\/|$)/i.test(props.url)}
            onClose={() => setBrowserPreviewOpen(false)}
            onDetectPorts={() => reader.browserDetectPorts()}
            onBrowserAction={(sid, input) => reader.browserAction(sid, input)}
            onReadFileBase64={props.onReadFileBase64}
            onOpenExternal={props.onOpenExternal}
            onSendVisualContext={(prompt) => {
              setDraft((prev) => (prev.trim() ? `${prev}\n\n${prompt}` : prompt))
              composer?.focus()
            }}
          />
          <TerminalDrawer
            open={terminalDrawerOpen()}
            sessionId={selected()}
            workspace={props.workspace}
            onClose={() => setTerminalDrawerOpen(false)}
            onStartTerminal={(sid) => reader.terminalStart(sid)}
            onReadTerminal={(sid, id, cursor) => reader.terminalRead(sid, id, cursor)}
            onWriteTerminal={async (sid, id, input) => {
              await reader.terminalWrite(sid, id, input)
            }}
            onStopTerminal={async (sid, id) => {
              await reader.terminalStop(sid, id)
            }}
            onSendOutputToAi={(prompt) => {
              setDraft((prev) => (prev.trim() ? `${prev}\n\n${prompt}` : prompt))
              composer?.focus()
            }}
            onOpenInMtty={() => void runShell(buildResumeInMttyCommand(props.workspace, selected()))}
          />
        </main>

        {/* Right Collapsible Sidebar (Usage/Billing, Steps, Diff, Terminal) */}
        <InspectorPanel
          open={inspectorOpen()}
          tab={inspectorTab()}
          onTabChange={(next) => {
            setInspectorTab(next)
            if (next === "changes") void refreshVcs()
            if (next === "usage" || next === "activity" || next === "plan") void refreshInspectorAux()
          }}
          onClose={() => setInspectorOpen(false)}
          sessionState={sessionStateDoc()}
          vcsStatus={vcsStatus()}
          vcsLoading={vcsLoading()}
          selectedDiffPath={selectedDiffPath()}
          selectedDiff={selectedDiff()}
          diffLoading={diffLoading()}
          onSelectDiffPath={(path) => {
            setSelectedDiffPath(path)
            const sessionID = resolveWorkspaceSessionId()
            if (sessionID) void loadDiff(sessionID, path)
          }}
          onRefreshVcs={() => void refreshVcs()}
          artifacts={view().artifacts}
          jobs={jobsData()}
          childSessions={childSessions()}
          onOpenChildSession={(sid) => void handleOpenChildSession(sid)}
          onFollowUpChild={handleFollowUpChild}
          onCancelChild={handleCancelChild}
          usage={usageData()}
          hourlyUsage={hourlyUsage()}
          quota={planQuota()}
          activeProvider={activeProvider()}
          contextUsage={view().latestContext}
          onRefreshUsage={() => void refreshUsageMetrics()}
          onOpenConfigDir={props.onOpenConfigDir}
          onRunShell={runShell}
          onCancelJob={handleCancelJob}
          onStopAllJobs={handleStopAllJobs}
          onOpenPath={props.onOpenPath}
          onPreviewPath={(path) => void handlePreviewPath(path)}
          onLoadWorkspaceWidgets={props.onLoadWorkspaceWidgets}
          onSendPrompt={(prompt) => void submit(prompt)}
          latestTurnPaths={latestTurnEditedPaths()}
          workspace={props.workspace}
          miaoWallet={miaoWallet()}
          miaoWalletBusy={miaoWalletBusy()}
          onSyncMiaoWallet={() => void refreshMiaoWallet(false)}
          onLoginMiaoGithub={() => void loginMiaoWalletGithub()}
          onOpenProviders={() => setProvidersOpen(true)}
          onOpenExternal={props.onOpenExternal}
          hasActiveSession={Boolean(selected())}
          onCompactSession={() => selected() && void reader.compact(selected()!).catch(fail)}
          onOpenModelPicker={() => setModelPickerOpen(true)}
          onFetchPrDetail={async (number) => {
            const sid = selected()
            if (!sid) return undefined
            return reader.prDetail(sid, number)
          }}
          onFetchPrList={async () => {
            const sid = selected()
            if (!sid) return undefined
            return reader.prList(sid, { state: "open", limit: 12 })
          }}
          onFetchRepoAccounts={async () => {
            const sid = selected()
            if (!sid) return undefined
            return reader.repoAccounts(sid)
          }}
          onCreatePr={async (input) => {
            const sid = selected()
            if (!sid) return undefined
            return reader.prCreate(sid, input)
          }}
          onCommentPr={async (number, body) => {
            const sid = selected()
            if (!sid) return undefined
            return reader.prComment(sid, number, body)
          }}
          onMergePr={async (number, method) => {
            const sid = selected()
            if (!sid) return undefined
            return reader.prMerge(sid, number, method)
          }}
          onClosePr={async (number) => {
            const sid = selected()
            if (!sid) return undefined
            return reader.prClose(sid, number)
          }}
          onOpenDeliveryProof={() => setProofModalOpen(true)}
          onExternalSyncStatus={() => reader.externalSyncStatus(props.workspace)}
          onOpenExternalSyncSettings={() => {
            setSettingsTab("sync")
            setSettingsOpen(true)
          }}
          acpSession={
            activeAcpSession() ??
            (selectedAcpAgent()
              ? {
                  id: `acp_draft_${selectedAcpAgent()!.id}`,
                  agentId: selectedAcpAgent()!.id,
                  agentLabel: selectedAcpAgent()!.label,
                  workspace: props.workspace,
                  title: selectedAcpAgent()!.label,
                  updatedAt: 0,
                  model: selectedAcpModelId(),
                  thoughtLevel: selectedAcpThoughtLevel(),
                  tier: activeAcpModelInfo().tier,
                  turns: [],
                }
              : undefined)
          }
          acpModelLabel={selectedAcpModelLabel()}
          acpThoughtLabel={selectedAcpThoughtLabel()}
          acpTier={activeAcpModelInfo().tier ?? activeAcpSession()?.tier}
          acpPlanQuota={activeAcpAgentMeta()?.planQuota}
          acpQuotaLoading={acpQuotaLoading()}
          acpProbing={Boolean(selectedAcpAgent() && acpProbingAgentId() === selectedAcpAgent()!.id)}
          onOpenAcpModelPicker={() => {
            const id = selectedAcpAgent()?.id
            if (id && activeAcpModelInfo().choices.length === 0) void ensureAcpAgentMeta(id)
            setAcpModelSearch("")
            setAcpModelMenuOpen(true)
          }}
          onRefreshAcpProbe={() => {
            const id = selectedAcpAgent()?.id
            if (id) void ensureAcpAgentMeta(id, true)
          }}
          onRefreshAcpQuota={() => {
            const id = selectedAcpAgent()?.id
            if (id) void refreshAcpQuota(id)
          }}
        />
      </div>

      {/* Rename / Delete Dialog */}
      <Show when={dialog()}>
        {(current) => (
          <div class="miao-backdrop-enter fixed inset-0 z-50 flex items-center justify-center bg-black/40 backdrop-blur-[4px]" onClick={() => setDialog(undefined)}>
            <form
              class="miao-modal-enter miao-modal-card w-96 max-w-[calc(100vw-4rem)] rounded-2xl border border-v2-border-border-muted bg-v2-background-bg-base p-5"
              onClick={(event) => event.stopPropagation()}
              onSubmit={(event) => {
                event.preventDefault()
                void confirmDialog()
              }}
            >
              <Show
                when={current().kind === "rename"}
                fallback={
                  <>
                    <h2 class="text-14-medium">{language.t("desktop.surface.dialog.deleteTitle")}</h2>
                    <p class="mt-2 text-12-regular leading-relaxed text-v2-text-text-muted">
                      {language.t("desktop.surface.dialog.deleteWarning", { title: current().title })}
                    </p>
                  </>
                }
              >
                <h2 class="text-14-medium">{language.t("desktop.surface.dialog.renameTitle")}</h2>
                <input
                  class="mt-3 w-full rounded-xl border border-v2-border-border-muted bg-v2-background-bg-deep px-3 py-2 text-13-regular outline-none focus:border-v2-border-border-strong"
                  value={current().title}
                  autofocus
                  onInput={(event) => {
                    const title = event.currentTarget.value
                    setDialog((previous) => (previous ? { ...previous, title } : previous))
                  }}
                />
              </Show>
              <div class="mt-5 flex justify-end gap-2">
                <button
                  type="button"
                  class="miao-press rounded-full px-4 py-1.5 text-12-medium text-v2-text-text-muted hover:bg-v2-background-bg-layer-02"
                  onClick={() => setDialog(undefined)}
                >
                  {language.t("desktop.surface.action.cancel")}
                </button>
                <button
                  type="submit"
                  class="miao-press rounded-full px-4 py-1.5 text-12-medium hover:opacity-90"
                  classList={{
                    "border border-v2-border-border-muted miao-rust-text": current().kind === "delete",
                    "bg-v2-text-text-base text-v2-background-bg-base": current().kind === "rename",
                  }}
                >
                  {current().kind === "delete" ? language.t("desktop.surface.action.delete") : language.t("desktop.surface.action.save")}
                </button>
              </div>
            </form>
          </div>
        )}
      </Show>

      {/* Create / Edit Group Dialog */}
      <Show when={groupDialog()}>
        {(current) => (
          <div
            class="miao-backdrop-enter fixed inset-0 z-50 flex items-center justify-center bg-black/40 backdrop-blur-[4px]"
            onClick={() => setGroupDialog(undefined)}
          >
            <form
              class="miao-modal-enter miao-modal-card w-96 max-w-[calc(100vw-4rem)] rounded-2xl border border-v2-border-border-muted bg-v2-background-bg-base p-5"
              onClick={(event) => event.stopPropagation()}
              onSubmit={(event) => {
                event.preventDefault()
                confirmGroupDialog()
              }}
            >
              <h2 class="text-14-medium">
                {current().kind === "create" ? desktop.t("sidebar.newGroup") : desktop.t("sidebar.editGroup")}
              </h2>
              <input
                class="mt-3 w-full rounded-xl border border-v2-border-border-muted bg-v2-background-bg-deep px-3 py-2 text-13-regular outline-none focus:border-v2-border-border-strong"
                placeholder={desktop.t("sidebar.groupNamePlaceholder")}
                value={current().name}
                autofocus
                onInput={(event) => {
                  const name = event.currentTarget.value
                  setGroupDialog((previous) => (previous ? { ...previous, name } : previous))
                }}
              />
              <div class="mt-3.5 flex items-center justify-between gap-2">
                <span class="text-11-medium text-v2-text-text-muted">{desktop.t("sidebar.groupColor")}</span>
                <div class="flex items-center gap-2">
                  <For each={GROUP_COLORS}>
                    {(swatch) => (
                      <button
                        type="button"
                        class="flex size-5 items-center justify-center rounded-full transition-transform hover:scale-110"
                        classList={{ "ring-2 ring-v2-text-text-base ring-offset-2 ring-offset-v2-background-bg-base": current().color === swatch.id }}
                        style={{ background: swatch.dot }}
                        onClick={() =>
                          setGroupDialog((previous) => (previous ? { ...previous, color: swatch.id } : previous))
                        }
                      />
                    )}
                  </For>
                </div>
              </div>
              <div class="mt-5 flex justify-end gap-2">
                <button
                  type="button"
                  class="miao-press rounded-full px-4 py-1.5 text-12-medium text-v2-text-text-muted hover:bg-v2-background-bg-layer-02"
                  onClick={() => setGroupDialog(undefined)}
                >
                  {language.t("desktop.surface.action.cancel")}
                </button>
                <button
                  type="submit"
                  disabled={!current().name.trim()}
                  class="miao-press rounded-full bg-v2-text-text-base px-4 py-1.5 text-12-medium text-v2-background-bg-base hover:opacity-90 disabled:opacity-35"
                >
                  {language.t("desktop.surface.action.save")}
                </button>
              </div>
            </form>
          </div>
        )}
      </Show>

      <CommandPalette open={paletteOpen()} commands={paletteCommands()} onClose={() => setPaletteOpen(false)} />
      <SettingsModal
        open={settingsOpen()}
        initialTab={settingsTab()}
        onClose={() => setSettingsOpen(false)}
        workspace={props.workspace}
        mode={mode()}
        autoApprove={autoApprove()}
        autoResume={autoResume()}
        onToggleAutoResume={() => setAutoResume(!autoResume())}
        closeBehavior={props.closeBehavior}
        onChangeCloseBehavior={props.onChangeCloseBehavior}
        remoteControl={remoteControl()}
        remoteControlBusy={remoteControlBusy()}
        onToggleRemoteControl={props.onSetRemoteControlEnabled ? () => void toggleRemoteControl() : undefined}
        models={catalog()}
        providerCatalog={providerCatalog()}
        providerBridge={effectiveProviderBridge()}
        onRefreshProviderCatalog={refreshProviderAndModelCatalog}
        onWalletChange={setMiaoWallet}
        modelHistory={modelHistory()}
        rememberedModel={preferredModel()}
        currentModelValue={modelValue()}
        currentModelName={activeModelLabel()}
        rowValue={rowValue}
        appInfo={props.appInfo}
        onSwitchMode={(next) => void switchMode(next)}
        onToggleAutoApprove={() => void toggleAutoApprove()}
        onSelectModel={(value, fallback) => void pickModelValue(value, fallback)}
        onRemoveModelHistory={removeHistoryEntry}
        onClearModelHistory={clearModelHistory}
        onPickWorkspace={() => props.onPickWorkspace(selected())}
        onOpenConfigDir={props.onOpenConfigDir}
        onCheckUpdate={props.onCheckUpdate}
        onInstallUpdate={props.onInstallUpdate}
        onOpenExternal={props.onOpenExternal}
        onExternalSyncStatus={() => reader.externalSyncStatus(props.workspace)}
        onExternalSyncConfigure={(input) =>
          reader.externalSyncConfigure({ ...input, workspace: props.workspace })
        }
        onExternalSyncRun={async (sources) => {
          const report = await reader.externalSyncRun({ sources, workspace: props.workspace })
          if (report.synced_sessions > 0) void refreshSessions().catch(() => {})
          return report
        }}
        onAcpList={() => reader.acpList()}
        onAcpAdd={async (input) => {
          const added = await reader.acpAdd(input)
          void refreshAcpAgents()
          return added
        }}
        onAcpRemove={async (name) => {
          const removed = await reader.acpRemove(name)
          void refreshAcpAgents()
          return removed
        }}
        onAcpProbe={(name) => reader.acpProbe(name, props.workspace)}
        onAcpChat={(agentId) => startAcpChat(agentId)}
      />
      <ProvidersModal
        open={providersOpen()}
        onClose={() => setProvidersOpen(false)}
        bridge={effectiveProviderBridge()}
        providerCatalog={providerCatalog()}
        models={catalog()}
        currentModelValue={modelValue()}
        rowValue={rowValue}
        onSelectModel={(value) => void pickModelValue(value)}
        onRefreshCatalog={refreshProviderAndModelCatalog}
        onOpenConfigDir={props.onOpenConfigDir}
        onWalletChange={setMiaoWallet}
      />
      <ModelPickerDialog
        open={modelPickerOpen()}
        models={catalog()}
        history={modelHistory()}
        currentValue={modelValue()}
        currentModelName={activeModelLabel()}
        rowValue={rowValue}
        onSelect={(value, fallback) => void pickModelValue(value, fallback)}
        onRemoveHistory={removeHistoryEntry}
        onClearHistory={clearModelHistory}
        onOpenProviders={() => setProvidersOpen(true)}
        onClose={() => setModelPickerOpen(false)}
      />
      <ImageLightbox image={lightbox()} onClose={() => setLightbox(undefined)} />
      <DocumentPreviewModal
        open={Boolean(previewPath())}
        path={previewPath()}
        loading={previewLoading()}
        error={previewError()}
        preview={previewDoc()}
        onOpenExternal={props.onOpenPath}
        onClose={() => {
          setPreviewPath(undefined)
          setPreviewDoc(undefined)
          setPreviewError(undefined)
        }}
      />
      <CheckpointRevertDialog
        open={Boolean(revertTarget())}
        promptPreview={revertTarget()?.prompt ?? ""}
        preview={revertPreviewData()}
        loading={revertLoading()}
        busy={revertBusy()}
        error={revertError()}
        onConfirm={(options) => void confirmCheckpointRevert(options)}
        onClose={() => setRevertTarget(undefined)}
      />

      <Show when={automationsOpen()}>
        <div
          class="fixed inset-0 z-50 flex items-center justify-center bg-black/45 p-4 backdrop-blur-[2px]"
          onClick={() => setAutomationsOpen(false)}
        >
          <div
            class="flex max-h-[85vh] w-full max-w-[700px] flex-col rounded-2xl border border-v2-border-border-muted bg-v2-background-bg-base p-4 shadow-2xl"
            onClick={(event) => event.stopPropagation()}
          >
            <div class="flex items-start justify-between gap-3">
              <div>
                <h3 class="text-14-medium text-v2-text-text-base">{desktop.t("automations.title")}</h3>
                <p class="mt-0.5 text-11-regular text-v2-text-text-faint">{desktop.t("automations.subtitle")}</p>
              </div>
              <button
                type="button"
                class="miao-press inline-flex size-7 items-center justify-center rounded-lg text-v2-text-text-faint hover:bg-v2-background-bg-layer-01 hover:text-v2-text-text-base"
                onClick={() => setAutomationsOpen(false)}
              >
                <XIcon class="size-4" />
              </button>
            </div>

            <Show when={legacyAutomations().length > 0}>
              <div class="mt-3 flex items-center justify-between gap-2 rounded-xl border border-amber-500/30 bg-amber-500/10 px-3 py-2 text-[11px] text-amber-800 dark:text-amber-200">
                <span>{desktop.t("automations.migrateBanner", { count: legacyAutomations().length })}</span>
                <button
                  type="button"
                  disabled={cronsBusy()}
                  class="miao-press shrink-0 rounded-lg bg-amber-600 px-2.5 py-1 text-[11px] font-medium text-white hover:opacity-90 disabled:opacity-50"
                  onClick={() => void migrateLegacyAutomations()}
                >
                  {desktop.t("automations.migrateButton")}
                </button>
              </div>
            </Show>

            <Show when={cronError()}>
              {(msg) => (
                <div class="mt-2 rounded-xl border border-red-500/30 bg-red-500/10 px-3 py-1.5 text-[11px] text-red-700 dark:text-red-300">
                  {msg()}
                </div>
              )}
            </Show>

            {/* Starter Templates */}
            <div class="mt-3">
              <div class="mb-1.5 text-[10.5px] font-medium text-v2-text-text-faint">
                {desktop.t("automations.presets")}
              </div>
              <div class="flex flex-wrap gap-1.5">
                <For each={automationPresets(desktop.isZh())}>
                  {(preset) => (
                    <button
                      type="button"
                      disabled={cronsBusy()}
                      class="miao-press inline-flex items-center gap-1.5 rounded-xl border border-v2-border-border-muted bg-v2-background-bg-deep/75 px-2.5 py-1.5 text-[11px] text-v2-text-text-base hover:border-v2-border-border-strong disabled:opacity-50"
                      onClick={() => void addAutomation(preset)}
                    >
                      <SparklesIcon class="size-3 shrink-0 miao-accent-text" />
                      <span>{preset.name}</span>
                      <span class="font-mono text-[10px] text-v2-text-text-faint">
                        · {formatScheduleLabel(preset.schedule, desktop.isZh())}
                      </span>
                    </button>
                  )}
                </For>
              </div>
            </div>

            {/* Custom Automation Builder */}
            <div class="mt-3 flex flex-col gap-2 rounded-xl border border-v2-border-border-muted/75 bg-v2-background-bg-deep/65 p-3">
              <div class="flex flex-wrap items-center gap-2">
                <input
                  type="text"
                  class="min-w-[180px] flex-1 rounded-xl border border-v2-border-border-muted bg-v2-background-bg-base px-2.5 py-1.5 text-[11.5px] outline-none placeholder:text-v2-text-text-faint focus:border-v2-border-border-strong"
                  placeholder={desktop.t("automations.newName")}
                  value={autoNameDraft()}
                  onInput={(event) => setAutoNameDraft(event.currentTarget.value)}
                />
                <div class="inline-flex items-center rounded-lg border border-v2-border-border-muted bg-v2-background-bg-base p-0.5 text-[11px]">
                  {(["daily", "weekdays", "interval", "custom"] as const).map((kind) => (
                    <button
                      type="button"
                      class="rounded-md px-2 py-0.5 font-medium"
                      classList={{
                        "miao-accent-pill": autoKindDraft() === kind,
                        "text-v2-text-text-faint hover:text-v2-text-text-base": autoKindDraft() !== kind,
                      }}
                      onClick={() => setAutoKindDraft(kind)}
                    >
                      {kind === "interval"
                        ? desktop.t("automations.scheduleInterval")
                        : kind === "weekdays"
                          ? desktop.t("automations.scheduleWeekdays")
                          : kind === "custom"
                            ? desktop.t("automations.scheduleCustom")
                            : desktop.t("automations.scheduleDaily")}
                    </button>
                  ))}
                </div>
                <Show when={autoKindDraft() === "interval"}>
                  <div class="inline-flex items-center gap-1">
                    <input
                      type="number"
                      min="5"
                      max="1440"
                      class="w-16 rounded-lg border border-v2-border-border-muted bg-v2-background-bg-base px-2 py-1 font-mono text-[11px] outline-none"
                      value={autoMinutesDraft()}
                      onInput={(event) => setAutoMinutesDraft(Math.max(5, Number(event.currentTarget.value) || 60))}
                    />
                    <span class="text-[11px] text-v2-text-text-faint">{desktop.t("automations.minutesUnit")}</span>
                  </div>
                </Show>
                <Show when={autoKindDraft() === "daily" || autoKindDraft() === "weekdays"}>
                  <input
                    type="time"
                    class="rounded-lg border border-v2-border-border-muted bg-v2-background-bg-base px-2 py-1 font-mono text-[11px] outline-none"
                    value={autoTimeDraft()}
                    onInput={(event) => setAutoTimeDraft(event.currentTarget.value)}
                  />
                </Show>
                <Show when={autoKindDraft() === "custom"}>
                  <input
                    type="text"
                    class="w-36 rounded-lg border border-v2-border-border-muted bg-v2-background-bg-base px-2 py-1 font-mono text-[11px] outline-none"
                    placeholder={desktop.t("automations.customCronPlaceholder")}
                    value={autoCustomCronDraft()}
                    onInput={(event) => setAutoCustomCronDraft(event.currentTarget.value)}
                  />
                </Show>
              </div>
              <div class="flex items-center gap-2">
                <input
                  type="text"
                  class="min-w-0 flex-1 rounded-xl border border-v2-border-border-muted bg-v2-background-bg-base px-2.5 py-1.5 text-[11.5px] outline-none placeholder:text-v2-text-text-faint focus:border-v2-border-border-strong"
                  placeholder={desktop.t("automations.newPrompt")}
                  value={autoPromptDraft()}
                  onInput={(event) => setAutoPromptDraft(event.currentTarget.value)}
                />
                <button
                  type="button"
                  disabled={cronsBusy() || !autoNameDraft().trim() || !autoPromptDraft().trim()}
                  class="miao-press shrink-0 rounded-xl miao-accent-bg px-3 py-1.5 text-11-medium text-white hover:opacity-90 disabled:opacity-40"
                  onClick={() => {
                    const kind = autoKindDraft()
                    const schedule: AutomationSchedule =
                      kind === "interval"
                        ? { kind: "interval", minutes: autoMinutesDraft() }
                        : kind === "weekdays"
                          ? { kind: "weekdays", time: autoTimeDraft() }
                          : kind === "custom"
                            ? { kind: "custom", cron: autoCustomCronDraft() }
                            : { kind: "daily", time: autoTimeDraft() }
                    void addAutomation({ name: autoNameDraft(), prompt: autoPromptDraft(), schedule }).then(() => {
                      if (!cronError()) {
                        setAutoNameDraft("")
                        setAutoPromptDraft("")
                      }
                    })
                  }}
                >
                  {cronsBusy() ? desktop.t("automations.saving") : desktop.t("automations.add")}
                </button>
              </div>
            </div>

            {/* Durable Engine Schedules List */}
            <div class="mt-3 flex min-h-0 flex-1 flex-col gap-2 overflow-y-auto">
              <Show
                when={engineCrons().length > 0}
                fallback={
                  <div class="rounded-xl border border-dashed border-v2-border-border-muted px-4 py-8 text-center text-11-regular text-v2-text-text-faint">
                    {cronsLoading() ? "…" : desktop.t("automations.empty")}
                  </div>
                }
              >
                <For each={engineCrons()}>
                  {(row) => {
                    const active = () => row.state === "scheduled"
                    const stateLabel = () => {
                      if (row.state === "scheduled") return desktop.t("automations.stateScheduled")
                      if (row.state === "cancelled") return desktop.t("automations.stateCancelled")
                      if (row.state === "expired") return desktop.t("automations.stateExpired")
                      if (row.state === "completed") return desktop.t("automations.stateCompleted")
                      return desktop.t("automations.stateFailed")
                    }
                    return (
                      <div class="flex items-start justify-between gap-3 rounded-xl border border-v2-border-border-muted/75 bg-v2-background-bg-deep/45 p-3">
                        <div class="min-w-0 flex-1">
                          <div class="flex flex-wrap items-center gap-1.5">
                            <span class="text-12-medium text-v2-text-text-base">
                              {row.name || row.input.prompt.slice(0, 48)}
                            </span>
                            <span
                              class="rounded-full px-2 py-0.5 text-[10px] font-medium"
                              classList={{
                                "miao-accent-pill": active(),
                                "bg-v2-background-bg-layer-02 text-v2-text-text-faint": !active(),
                              }}
                            >
                              {stateLabel()}
                            </span>
                            <span class="rounded-full border border-v2-border-border-muted px-1.5 py-0.5 text-[10px] text-v2-text-text-faint">
                              {row.source === "operator"
                                ? desktop.t("automations.sourceOperator")
                                : desktop.t("automations.sourceAgent")}
                            </span>
                            <span class="font-mono text-[10.5px] text-v2-text-text-muted">
                              {formatCronHumanLabel(row.cron, desktop.isZh())} ({row.cron})
                            </span>
                          </div>
                          <p class="mt-1 line-clamp-2 text-[11px] text-v2-text-text-muted">{row.input.prompt}</p>
                          <div class="mt-1.5 flex flex-wrap items-center gap-3 text-[10.5px] text-v2-text-text-faint">
                            <Show when={active() && row.next_occurrence_ms}>
                              <span>
                                {desktop.t("automations.nextRun", {
                                  time: formatNextOccurrence(row.next_occurrence_ms, desktop.isZh()),
                                })}
                              </span>
                            </Show>
                            <span>
                              {desktop.t("automations.stats", {
                                fired: row.fired_count,
                                skipped: row.skipped_count,
                              })}
                            </span>
                            <Show when={row.timezone}>
                              <span class="font-mono">{row.timezone}</span>
                            </Show>
                          </div>
                        </div>
                        <div class="flex shrink-0 flex-wrap items-center gap-1.5">
                          <button
                            type="button"
                            disabled={cronsBusy()}
                            class="miao-press rounded-lg border border-v2-border-border-muted px-2 py-1 text-[11px] text-v2-text-text-base hover:bg-v2-background-bg-layer-01 disabled:opacity-40"
                            onClick={() => void runCronNow(row)}
                          >
                            {desktop.t("automations.runNow")}
                          </button>
                          <button
                            type="button"
                            class="miao-press rounded-lg border border-v2-border-border-muted px-2 py-1 text-[11px] text-v2-text-text-muted hover:bg-v2-background-bg-layer-01 hover:text-v2-text-text-base"
                            onClick={() => void openCronSession(row.session_id)}
                          >
                            {desktop.t("automations.openSession")}
                          </button>
                          <Show
                            when={active()}
                            fallback={
                              <button
                                type="button"
                                disabled={cronsBusy()}
                                class="miao-press rounded-lg miao-accent-pill px-2 py-1 text-[11px] font-medium hover:opacity-90 disabled:opacity-40"
                                onClick={() => void rearmWorkspaceCron(row)}
                              >
                                {desktop.t("automations.rearm")}
                              </button>
                            }
                          >
                            <button
                              type="button"
                              disabled={cronsBusy()}
                              class="miao-press rounded-lg border border-v2-border-border-muted px-2 py-1 text-[11px] text-v2-text-text-faint hover:bg-v2-background-bg-layer-01 hover:text-v2-text-text-base disabled:opacity-40"
                              onClick={() => void cancelWorkspaceCron(row)}
                            >
                              {desktop.t("automations.stop")}
                            </button>
                          </Show>
                        </div>
                      </div>
                    )
                  }}
                </For>
              </Show>
            </div>
          </div>
        </div>
      </Show>

      <Show when={memoryModalOpen()}>
        <div
          class="fixed inset-0 z-50 flex items-center justify-center bg-black/45 p-4 backdrop-blur-[2px]"
          onClick={() => setMemoryModalOpen(false)}
        >
          <div
            class="flex max-h-[85vh] w-full max-w-[740px] flex-col rounded-2xl border border-v2-border-border-muted bg-v2-background-bg-base p-4 shadow-2xl"
            onClick={(event) => event.stopPropagation()}
          >
            <div class="flex items-start justify-between gap-3">
              <div>
                <h3 class="text-14-medium text-v2-text-text-base">{desktop.t("memory.title")}</h3>
                <p class="mt-0.5 text-11-regular text-v2-text-text-faint">{desktop.t("memory.subtitle")}</p>
              </div>
              <button
                type="button"
                class="miao-press inline-flex size-7 items-center justify-center rounded-lg text-v2-text-text-faint hover:bg-v2-background-bg-layer-01 hover:text-v2-text-text-base"
                onClick={() => setMemoryModalOpen(false)}
              >
                <XIcon class="size-4" />
              </button>
            </div>

            <div class="mt-3 flex flex-wrap items-center justify-between gap-2">
              <div class="inline-flex items-center rounded-xl border border-v2-border-border-muted/70 bg-v2-background-bg-deep p-0.5 text-11-medium">
                <button
                  type="button"
                  class="miao-press rounded-lg px-2.5 py-1"
                  classList={{
                    "bg-v2-background-bg-base text-v2-text-text-base shadow-xs": memoryDocKind() === "memory",
                    "text-v2-text-text-faint hover:text-v2-text-text-base": memoryDocKind() !== "memory",
                  }}
                  onClick={() => void loadMemoryDoc("memory")}
                >
                  {desktop.t("memory.tabMemory")}
                </button>
                <button
                  type="button"
                  class="miao-press rounded-lg px-2.5 py-1"
                  classList={{
                    "bg-v2-background-bg-base text-v2-text-text-base shadow-xs": memoryDocKind() === "agents",
                    "text-v2-text-text-faint hover:text-v2-text-text-base": memoryDocKind() !== "agents",
                  }}
                  onClick={() => void loadMemoryDoc("agents")}
                >
                  {desktop.t("memory.tabAgents")}
                </button>
              </div>

              <div class="flex items-center gap-2 text-[11px]">
                <span
                  class="rounded-full px-2 py-0.5 font-medium"
                  classList={{
                    "miao-accent-pill": memoryDocExists(),
                    "bg-v2-background-bg-layer-02 text-v2-text-text-faint": !memoryDocExists(),
                  }}
                >
                  {memoryDocExists() ? desktop.t("memory.exists") : desktop.t("memory.notCreated")}
                </span>
                <span class="max-w-[260px] truncate font-mono text-v2-text-text-faint" title={memoryDocPath()}>
                  {workspaceDocRelativePath(memoryDocKind())}
                </span>
              </div>
            </div>

            <Show when={memoryDocError()}>
              {(msg) => (
                <div class="miao-rust-surface mt-2 rounded-xl border px-3 py-1.5 text-11-regular">{msg()}</div>
              )}
            </Show>

            <textarea
              class="mt-3 min-h-[300px] flex-1 resize-y rounded-xl border border-v2-border-border-muted bg-v2-background-bg-deep p-3 font-mono text-[12px] leading-relaxed text-v2-text-text-base outline-none placeholder:text-v2-text-text-faint focus:border-v2-border-border-strong"
              placeholder={desktop.t("memory.placeholder")}
              disabled={memoryDocLoading()}
              value={memoryDocDraft()}
              onInput={(event) => setMemoryDocDraft(event.currentTarget.value)}
            />

            <div class="mt-3 flex flex-wrap items-center justify-between gap-2">
              <div class="flex flex-wrap items-center gap-1.5">
                <button
                  type="button"
                  class="miao-press rounded-xl border border-v2-border-border-muted px-2.5 py-1.5 text-11-medium text-v2-text-text-muted hover:bg-v2-background-bg-layer-01 hover:text-v2-text-text-base"
                  onClick={() => setMemoryDocDraft(workspaceDocTemplate(memoryDocKind(), desktop.isZh()))}
                >
                  {desktop.t("memory.insertTemplate")}
                </button>
                <button
                  type="button"
                  disabled={busy()}
                  class="miao-press miao-accent-pill inline-flex items-center gap-1 rounded-xl px-2.5 py-1.5 text-11-medium hover:opacity-90 disabled:opacity-45"
                  onClick={generateMemoryWithAi}
                >
                  <SparklesIcon class="size-3 shrink-0" />
                  <span>{desktop.t("memory.generateWithAi")}</span>
                </button>
              </div>

              <div class="flex items-center gap-2">
                <Show when={memoryDocNotice()}>
                  {(notice) => <span class="text-11-regular miao-accent-text">{notice()}</span>}
                </Show>
                <button
                  type="button"
                  disabled={memoryDocSaving() || memoryDocLoading() || !props.onWriteWorkspaceDoc}
                  class="miao-press rounded-xl miao-accent-bg px-3.5 py-1.5 text-12-medium text-white hover:opacity-90 disabled:opacity-45"
                  onClick={() => void saveMemoryDoc()}
                >
                  {memoryDocSaving() ? desktop.t("memory.saving") : desktop.t("memory.save")}
                </button>
              </div>
            </div>
          </div>
        </div>
      </Show>
      <DeliveryProofModal
        open={proofModalOpen()}
        onClose={() => setProofModalOpen(false)}
        onLoadProof={async () => {
          const sid = selected()
          if (!sid) throw new Error("No active session")
          return reader.deliveryProof(sid)
        }}
      />
      <BranchRaceModal
        open={raceModalOpen()}
        onClose={() => setRaceModalOpen(false)}
        initialPrompt={draft()}
        initialVerifyCommand={loadWorkspaceVerifyCommand(props.workspace ?? "")}
        models={catalog()}
        activeRace={activeRace()}
        onStartRace={async (input) => {
          const sid = selected()
          if (!sid) throw new Error("No active session")
          const info = await reader.branchRaceStart(sid, input)
          setActiveRace(info)
          void refreshSessions()
          void refreshWorktrees()
          return info
        }}
        onPollStatus={async (race) =>
          reader.branchRaceStatus(
            race.candidates.map((cand) => ({
              session_id: cand.session_id,
              worktree_path: cand.worktree_path,
              label: cand.label,
            })),
          )
        }
        onVerifyCandidate={async (worktreePath, command) => reader.branchRaceVerify(worktreePath, command)}
        onAdoptWinner={async (race, winnerSessionId, winnerWorktreePath) => {
          const res = await reader.branchRaceAdopt({
            parentSessionId: race.parent_session_id,
            winnerSessionId,
            winnerWorktreePath,
            cleanupWorktrees: race.candidates.map((c) => c.worktree_name),
            cleanupSessions: race.candidates.map((c) => c.session_id),
          })
          setActiveRace(undefined)
          void refreshSessions()
          void refreshWorktrees()
          void refreshVcs()
          return res
        }}
        onDiscardRace={async (race) => {
          await reader.branchRaceDiscard({
            parentSessionId: race.parent_session_id,
            cleanupWorktrees: race.candidates.map((c) => c.worktree_name),
            cleanupSessions: race.candidates.map((c) => c.session_id),
          })
          setActiveRace(undefined)
          void refreshSessions()
          void refreshWorktrees()
        }}
        onOpenBranchSession={(sessionId) => {
          const match = sessions().find((item) => item.id === sessionId)
          void open(
            match ?? {
              id: sessionId,
              title: "",
              updatedAt: Date.now(),
              pinned: false,
              archived: false,
              location: props.workspace,
            },
            { skipWorkspaceSync: true },
          )
        }}
      />

      <SessionHandoffModal
        open={handoffModalOpen()}
        onClose={() => setHandoffModalOpen(false)}
        sessionId={selected()}
        sessionTitle={displayTitle(state()?.title, sessions().find((s) => s.id === selected())?.preview)}
        workspace={props.workspace}
        remoteControl={remoteControl()}
        remoteControlBusy={remoteControlBusy()}
        onToggleRemoteControl={props.onSetRemoteControlEnabled ? () => void toggleRemoteControl() : undefined}
        cliResumeCommand={buildResumeInCliCommand(selected())}
        onOpenInMtty={() => void runShell(buildResumeInMttyCommand(props.workspace, selected()))}
        onExportBundle={async () => {
          const sid = selected()
          if (!sid) throw new Error("No active session")
          const [recapRes, headRes, diffRes] = await Promise.all([
            reader.recap(sid).catch(() => undefined),
            vcsStatus()?.repository ? runShell("git rev-parse --short=12 HEAD").catch(() => undefined) : Promise.resolve(undefined),
            vcsStatus()?.repository ? runShell("git diff HEAD").catch(() => undefined) : Promise.resolve(undefined),
          ])
          const messages: HandoffMessage[] = []
          for (const item of view().timeline) {
            if ((item.kind === "user" || item.kind === "assistant") && item.text.trim()) {
              messages.push({ role: item.kind, text: item.text.trim() })
            }
          }
          const vcs = vcsStatus()
          const payload = clampHandoffPayload({
            sessionId: sid,
            title: displayTitle(state()?.title, sessions().find((s) => s.id === sid)?.preview),
            workspace: props.workspace,
            sourceHost: remoteControl()?.host_name ?? undefined,
            recap: recapRes?.text,
            messages,
            branch: vcs?.branch ?? undefined,
            headSha: headRes?.exitCode === 0 ? headRes.output.trim() : undefined,
            changedFiles: (vcs?.files ?? []).map((f) => f.path),
            dirtyPatch: diffRes?.exitCode === 0 && diffRes.output.trim() ? diffRes.output : undefined,
          })
          return sealHandoffBundle(payload)
        }}
        onRestoreBundle={async (bundle, shouldApplyPatch) => {
          const newId = `ses_${crypto.randomUUID().replaceAll("-", "").slice(0, 24)}`
          await reader.initialize(newId, `[Migrated] ${bundle.title}`)
          await applyRememberedModelIfNeeded(newId, undefined)
          let patchApplied = false
          if (shouldApplyPatch && bundle.git?.dirtyPatch && vcsStatus()?.repository) {
            const bytes = new TextEncoder().encode(bundle.git.dirtyPatch)
            let bin = ""
            for (const b of bytes) bin += String.fromCharCode(b)
            const b64 = btoa(bin)
            const isWin = typeof navigator !== "undefined" && /windows/i.test(navigator.userAgent)
            const cmd = isWin
              ? `powershell -NoProfile -Command "[System.Text.Encoding]::UTF8.GetString([Convert]::FromBase64String('${b64}')) | git apply --3way"`
              : `printf '%s' '${b64}' | base64 -d | git apply --3way`
            const res = await runShell(cmd).catch(() => ({ exitCode: 1, output: "" }))
            patchApplied = res.exitCode === 0
          }
          const prompt = buildRestoredSessionPrompt(bundle, patchApplied, desktop.isZh())
          await reader.admit(newId, prompt)
          void open(
            {
              id: newId,
              title: `[Migrated] ${bundle.title}`,
              updatedAt: Date.now(),
              pinned: false,
              archived: false,
              location: props.workspace,
            },
            { skipWorkspaceSync: true },
          )
          void refreshSessions()
          void refreshVcs(newId)
          return { patchApplied }
        }}
      />
    </div>
  )
}

function readFileBase64(file: File): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader()
    reader.onload = () => resolve(String(reader.result).split(",")[1] ?? "")
    reader.onerror = () => reject(new AttachmentError("read_failed", file.name))
    reader.readAsDataURL(file)
  })
}

import { EngineHttpClient, type EngineEvent, type EngineProgress } from "@miao/client/engine"
import {
  EngineSessionShapeError,
  catalogToSummaries,
  snapshotToState,
  type EngineCatalogRow,
  type EngineSessionState,
  type EngineSessionSummary,
  type EngineSnapshot,
} from "./engine-session"

/**
 * What the reader needs from a transport. `EngineHttpClient` provides it; a test
 * can provide the same shape without a socket, because the HTTP behaviour itself
 * is covered where the transport lives (`packages/client`).
 */
/** One `model_catalog` row, exactly as the engine serializes it. */
export type EngineModelRow = {
  /** Fields this layer does not read stay visible rather than rejected. */
  [key: string]: unknown
  account?: unknown
  model?: unknown
  model_key?: unknown
  protocol?: unknown
  route_id?: unknown
  variants?: string[]
}

/** One `provider_catalog` row returned by the engine. */
export type EngineProviderCatalogRow = {
  id: string
  name: string
  models: number
  configured: boolean
  accounts: number
}

/** The engine caps one `events` page at 100; a shorter page ends the tail. */
const EVENT_PAGE = 100

/**
 * The streamed text one progress frame carries, if any. Captured frames wrap
 * the normalized delta ({kind: "provider.delta", data: {delta: {kind:
 * "text.delta", text}}}); tolerate the bare normalized shape too.
 */
export function progressDeltaText(event: EngineProgress): string | undefined {
  if (event.kind === "text.delta" && typeof event.text === "string") return event.text
  if (event.kind === "provider.delta") {
    const data = event.data as { delta?: { kind?: string; text?: string } } | undefined
    const delta = data?.delta
    if (delta?.kind === "text.delta" && typeof delta.text === "string") return delta.text
  }
  return undefined
}

/**
 * The streamed reasoning text one progress frame carries, if any.
 */
export function progressReasoningDeltaText(event: EngineProgress): string | undefined {
  if (event.kind === "reasoning.delta" && typeof event.text === "string") return event.text
  if (event.kind === "provider.delta") {
    const data = event.data as { delta?: { kind?: string; text?: string } } | undefined
    const delta = data?.delta
    if (delta?.kind === "reasoning.delta" && typeof delta.text === "string") return delta.text
  }
  return undefined
}

export type EngineVcsFile = {
  path: string
  kind?: string
  index?: string
  worktree?: string
  original?: string
}

export type EngineVcsStatus = {
  repository: boolean
  root?: string
  branch?: string | null
  detached?: boolean
  upstream?: string | null
  ahead?: number | null
  behind?: number | null
  files?: EngineVcsFile[]
  total?: number
  truncated?: boolean
}

export type EngineVcsDiff = {
  path: string
  diff: string | null
  untracked?: boolean
  truncated?: boolean
  repository?: boolean
}

export type EngineWorktree = {
  name: string
  path: string
  branch?: string
  main: boolean
}

export type EngineExternalSyncSource = {
  id: string
  label: string
  description: string
  detected: boolean
  enabled: boolean
  session_count: number
  synced_count: number
  rule_count: number
  base_path: string
}

export type EngineExternalSyncStatus = {
  config: {
    enabled: string[]
    auto_sync_on_startup: boolean
    sync_memories: boolean
  }
  sources: EngineExternalSyncSource[]
}

export type EngineExternalSyncRunReport = {
  synced_sessions: number
  skipped_sessions: number
  synced_memories: number
  by_source: Array<{
    id: string
    synced_sessions: number
    skipped_sessions: number
    synced_memories: number
    error?: string
  }>
}

export type EnginePendingInput = {
  id: string
  session_id: string
  prompt: string
  delivery: "steer" | "queue"
  admitted_seq: number
  recorded_at_ms?: number
}

export type EngineRevertPreview = {
  available: boolean
  reason?: string
  boundary_seq?: number
  snapshot_id?: string | number
  restore?: string[]
  remove?: string[]
  conflicts?: Array<{ path?: string; reason?: string } | string>
  external_side_effects?: string
}

export type EngineRepoInfo = {
  repository: boolean
  supported: boolean
  provider: string
  host?: string
  owner?: string
  repo?: string
  branch?: string
  remote?: string
  fork_owner?: string
  reason?: string
}

export type EnginePrSummary = {
  number: number
  title: string
  state: string
  draft: boolean
  url: string
  head_branch: string
  base_branch: string
  author: string
  updated_at: string
}

export type EnginePrCheck = {
  name: string
  status: string
  conclusion: string
  bucket: "passed" | "failed" | "pending" | string
  url?: string
}

export type EnginePrReviewNote = {
  author: string
  state?: string
  body: string
  submitted_at?: string
}

export type EngineGuideEntry = {
  kind: string
  risk: string
  title: string
  author?: string
  url?: string
}

export type EnginePrDetail = {
  number: number
  title: string
  state: string
  draft: boolean
  url: string
  branch: string
  base_branch: string
  author: string
  head_sha: string
  passed_checks: number
  pending_checks: number
  failed_checks: EnginePrCheck[]
  checks: EnginePrCheck[]
  review_notes: EnginePrReviewNote[]
  guide: EngineGuideEntry[]
  authenticated: boolean
  cached: boolean
}

export type EnginePrListResponse = {
  repo: EngineRepoInfo
  authenticated: boolean
  pulls: EnginePrSummary[]
}

export type EnginePrDetailResponse = {
  repo: EngineRepoInfo
  pr: EnginePrDetail | null
}

export type EngineRepoAccount = {
  source: "env" | "gh_cli" | string
  login?: string | null
}

export type EngineRepoAccountsResponse = {
  host: string
  active?: string | null
  credential_store?: string
  accounts: EngineRepoAccount[]
}

export type EnginePrCreateResponse = {
  number: number
  title: string
  state: string
  html_url: string
  head: string
  base: string
}

export type EnginePrCommentResponse = {
  id: number
  html_url: string
}

export type EnginePrMergeResponse = {
  merged: boolean
  sha?: string | null
}

export type EnginePrCloseResponse = {
  number: number
  state: string
  html_url: string
}

export type EngineAcpTrustTier = "official" | "community" | "custom"

export type EngineAcpCatalogEntry = {
  id: string
  name: string
  description: string
  homepage: string
  trust: EngineAcpTrustTier
  command: string[]
  install_hint: string
  available_on_path?: boolean
}

export type EngineAcpAgentEntry = {
  name: string
  command: string[]
  description?: string
  trust: EngineAcpTrustTier
  source_url?: string
  version?: string
  sha256?: string
  install_dir?: string
  auto_approve: boolean
  installed: boolean
  available_on_path: boolean
}

export type EngineAcpListResponse = {
  tools_root: string
  agents: EngineAcpAgentEntry[]
  catalog: EngineAcpCatalogEntry[]
}

export type EngineAcpCapabilityAffordance = {
  key: "load_session" | "permission_modes" | "rollback" | "approvals" | string
  label: string
  supported: boolean
  disabled_reason?: string
}

export type EngineAcpModelOption = {
  id: string
  name: string
  description?: string
}

export type EngineAcpConfigChoice = {
  value: string
  name: string
  description?: string
}

export type EngineAcpConfigOption = {
  id: string
  name: string
  category?: string
  current_value?: string
  options: EngineAcpConfigChoice[]
}

export type EngineAcpTurnUsage = {
  input_tokens: number
  output_tokens: number
  cached_read_tokens?: number
  cached_write_tokens?: number
  thought_tokens?: number
  total_tokens: number
}

export type EngineAcpContextUsage = {
  used: number
  size: number
}

export type EngineAcpPlanEntry = {
  content: string
  status: string
  priority?: string
}

export type EngineAcpQuotaBucket = {
  id: string
  name: string
  window?: string
  remaining_fraction: number
  reset_time?: string
  description?: string
}

export type EngineAcpQuotaGroup = {
  name: string
  description?: string
  buckets: EngineAcpQuotaBucket[]
}

export type EngineAcpPlanQuota = {
  description?: string
  groups: EngineAcpQuotaGroup[]
}

export type EngineAcpQuotaResponse = {
  agent: string
  plan_quota?: EngineAcpPlanQuota | null
}

export type EngineAcpProbeResult = {
  agent: string
  reachable: boolean
  capabilities: {
    load_session: boolean
    permission_modes: boolean
    rollback: boolean
    approvals: boolean
    readonly_declared: boolean
  }
  honesty_matrix: EngineAcpCapabilityAffordance[]
  agent_info?: Record<string, unknown>
  models?: EngineAcpModelOption[]
  current_model?: string
  config_options?: EngineAcpConfigOption[]
  tier?: string
  plan_quota?: EngineAcpPlanQuota
  error?: string
}

export type EngineAcpToolCallSummary = {
  id: string
  title: string
  status: string
}

export type EngineAcpCapabilityViolation = {
  action: string
  reason: string
}

export type EngineAcpRunStartResponse = {
  run_id: string
  agent: string
  state: "running"
}

export type EngineAcpPromptAttachment = {
  data: string
  mime: string
  name?: string
}

export type EngineAcpRunStatus = {
  run_id: string
  agent: string
  state: "running" | "done" | "error" | "cancelled"
  session_id?: string | null
  stop_reason?: string | null
  text: string
  tool_calls: EngineAcpToolCallSummary[]
  capabilities?: EngineAcpProbeResult["capabilities"] | null
  honesty_matrix?: EngineAcpCapabilityAffordance[] | null
  effective_permission?: "read_only" | "prompted" | "auto_approve" | null
  model?: string | null
  thought_level?: string | null
  models?: EngineAcpModelOption[]
  config_options?: EngineAcpConfigOption[]
  tier?: string | null
  usage?: EngineAcpTurnUsage | null
  context_usage?: EngineAcpContextUsage | null
  plan?: EngineAcpPlanEntry[]
  violations?: EngineAcpCapabilityViolation[]
  stderr_tail?: string | null
  error?: string | null
}

export type EngineDetectedDevPort = {
  port: number
  label: string
  url: string
}

export type EngineTodoItem = {
  id?: string
  content: string
  status: "pending" | "in_progress" | "waiting" | "blocked" | "completed" | "cancelled"
  priority?: "high" | "medium" | "low"
  verified?: boolean
  depends_on?: string[]
}

export type EngineSessionStateDocument = {
  todos?: { revision?: number; value?: EngineTodoItem[] | { todos?: EngineTodoItem[] } } | null
  goal?: {
    revision?: number
    value?: {
      objective?: string
      status?: string
      evidence?: string | null
      stop_when?: string[]
    }
  } | null
  plan?: {
    revision?: number
    value?: {
      summary?: string
      steps?: string[]
      status?: string
      transcribed?: boolean
    }
  } | null
}

export type EngineHourlyBucket = {
  start_ms?: number
  tokens?: number
  turns?: number
  cost_micros?: number
}

export type EngineCronRow = {
  cron_id: string
  session_id: string
  name?: string
  source?: string
  location?: string
  cron: string
  pattern?: string
  timezone?: string
  state: string
  fired_count: number
  skipped_count: number
  next_occurrence_ms: number | null
  first_occurrence_ms: number
  expires_at_ms: number
  input: {
    prompt: string
    cron: string
    recurring: boolean
    delivery: "steer" | "queue"
  }
}

export type EngineTerminalInfo = {
  id: string
  exit?: Record<string, unknown> | null
}

export type EngineDeliverySandboxAttestation = {
  enabled: boolean
  backend: "seatbelt" | "landlock" | "appcontainer" | "confined" | "none" | string
  network_allowed: boolean
  mode: string
  auto_approve: boolean
  safe_autopilot: boolean
  zero_secret_env: boolean
  writable_root: string
  approvals_count: number
  auto_allowed_count: number
  denied_escalations: number
}

export type EngineDeliveryVerificationReceipt = {
  source: string
  command: string
  ok: boolean
  exit_code?: number | null
}

export type EngineDeliveryChanges = {
  repository: boolean
  branch?: string | null
  head_sha?: string | null
  file_count: number
  additions: number
  deletions: number
  files: string[]
}

export type EngineDeliveryEfficiency = {
  turns: number
  tool_calls: number
  input_tokens: number
  output_tokens: number
  cache_read_tokens: number
  cache_hit_ratio?: number | null
  cost_amount: number
  currency: string
}

export type EngineDeliveryProof = {
  session_id: string
  title: string
  generated_at_ms: number
  verified_status: "verified" | "failed" | "unverified" | string
  proof_sha256: string
  proof_short_id: string
  sandbox: EngineDeliverySandboxAttestation
  verifications: EngineDeliveryVerificationReceipt[]
  changes: EngineDeliveryChanges
  efficiency: EngineDeliveryEfficiency
  markdown: string
}

export type EngineRaceModelBinding = {
  protocol: string
  model: string
  route_id?: string
  variant?: string
}

export type EngineRaceCandidateSpec = {
  label: string
  strategy_hint?: string
  model?: EngineRaceModelBinding
}

export type EngineRaceCandidate = {
  session_id: string
  label: string
  worktree_name: string
  worktree_path: string
  branch: string
  strategy_hint?: string
  model?: string
}

export type EngineRaceInfo = {
  race_id: string
  parent_session_id: string
  base_commit: string
  shared_prefix_messages: number
  dirty_patch_propagated: boolean
  verify_command?: string
  candidates: EngineRaceCandidate[]
}

export type EngineRaceCandidateRef = {
  session_id: string
  worktree_path: string
  label?: string
}

export type EngineRaceCandidateStatus = {
  session_id: string
  label?: string
  worktree_path: string
  state: "running" | "idle" | "needs_input" | "unknown" | string
  turns: number
  input_tokens: number
  output_tokens: number
  cache_read_tokens: number
  cache_hit_ratio?: number
  cost_amount: number
  currency: string
  changed_files: string[]
  additions: number
  deletions: number
  diff_preview: string
  last_message: string
}

export type EngineRaceVerifyResult = {
  worktree_path: string
  command: string
  ok: boolean
  exit_code: number
  duration_ms: number
  output: string
}

export type EngineRaceAdoptResult = {
  parent_session_id: string
  winner_session_id: string
  applied_files: string[]
  cleaned_worktrees: string[]
  archived_sessions: string[]
}

export type EngineRaceDiscardResult = {
  cleaned_worktrees: string[]
  archived_sessions: string[]
}

export type EngineTerminalStartResult = {
  id: string
  rows: number
  cols: number
  sandbox_profile?: string
  network_allowed?: boolean
}

export type EngineTerminalReadResult = {
  id: string
  output: string
  cursor: number
  retained_from?: number
  dropped?: number
  truncated?: boolean
  exit?: Record<string, unknown> | null
}

export type EngineHourlyModel = {
  provider?: string | null
  model?: string
  input?: number
  output?: number
  cache_read?: number
  turns?: number
  cost_micros?: number
}

export type EngineProviderSpend = {
  provider?: string
  currency?: string
  cost_micros?: number
  saved_micros?: number
  rated_turns?: number
}

export type EngineHourlyUsage = {
  buckets?: EngineHourlyBucket[]
  models?: EngineHourlyModel[]
  providers?: EngineProviderSpend[]
  totals?: {
    input?: number
    output?: number
    cache_read?: number
    turns?: number
    tokens?: number
    cost_micros?: number
    cost_turns?: number
    cache_hit_ratio?: number | null
  }
  truncated?: boolean
}

export type EngineQuotaWindow = {
  id?: string
  label?: string
  unit?: string
  used?: number
  limit?: number
  percent?: number
  status?: string
  resets_at_ms?: number | null
}

export type EngineAccountBalance = {
  currency?: string
  amount?: number
  granted?: number
  topped_up?: number
  total?: number
  used?: number
}

export type EnginePlanQuota = {
  pending?: boolean
  providers?: Array<{
    provider?: string
    label?: string
    credential_id?: string
    plan?: string
    windows?: EngineQuotaWindow[]
    balances?: EngineAccountBalance[]
  }>
}

export type EngineRecoveryCall = {
  call_id: string
  run_id: string
  tool: string
  origin: string
  outcome: string
  resolution?: Record<string, unknown> | null
}

export type EngineChildSession = {
  session_id: string
  title: string
  parent_message_seq?: number
  created_at_ms?: number | null
  updated_at_ms?: number | null
  message_count?: number
  status?: "busy" | "idle" | string
  description?: string | null
  explore?: boolean | null
  background?: boolean | null
  agent?: string | null
  age_ms?: number | null
  idle_ms?: number | null
  stalled?: boolean
  run?: {
    id?: string
    state?: string
    reason?: string
    started_at_ms?: number
  } | null
  tokens?: {
    input?: number
    output?: number
    cached?: number
  } | null
  tools?: Array<{ name?: string; state?: string }> | null
}

export type EngineTransport = {
  request(method: string, params?: unknown): Promise<unknown>
  subscribe(session: string, after?: number): Promise<void>
  /** Optional: release the underlying per-Session event stream once no listeners remain. */
  unsubscribe?(session: string): void
  onEvent(handler: (event: EngineEvent) => void): void
  /** Optional: older transports carry committed events only. */
  onProgress?(handler: (event: EngineProgress) => void): void
  /** Optional: fired when a per-Session event stream ends unexpectedly so the reader can reconnect. */
  onStreamEnd?(handler: (session: string, error: unknown) => void): void
  close(): Promise<void>
}

/**
 * One window's attachment to a local engine: catalog, one Session's header,
 * committed events, and the two writes a conversation needs — create a
 * Session, admit a prompt. Everything else stays out until a caller asks,
 * so no other surface here can start model work by accident.
 */
export function createEngineReader(input: {
  url: string
  token: string
  timeoutMs?: number
  transport?: EngineTransport
}) {
  const transport = input.transport ?? new EngineHttpClient(input)
  const listeners = new Map<string, Set<(event: EngineEvent) => void>>()
  const progressListeners = new Map<string, Set<(event: EngineProgress) => void>>()
  transport.onProgress?.((event) => {
    const sessionID = event.session_id
    if (!sessionID) return
    for (const listener of progressListeners.get(sessionID) ?? []) listener(event)
  })
  const forwarded = new Set<string>()
  const cursors = new Map<string, number>()
  const reconnectTimers = new Map<string, ReturnType<typeof setTimeout>>()
  const reconnectAttempts = new Map<string, number>()
  let closed = false

  const clearReconnect = (sessionID: string) => {
    const timer = reconnectTimers.get(sessionID)
    if (timer !== undefined) {
      clearTimeout(timer)
      reconnectTimers.delete(sessionID)
    }
  }

  const scheduleReconnect = (sessionID: string) => {
    if (closed || reconnectTimers.has(sessionID)) return
    const active = listeners.get(sessionID)
    if (!active || active.size === 0) return
    const attempt = (reconnectAttempts.get(sessionID) ?? 0) + 1
    reconnectAttempts.set(sessionID, attempt)
    const delayMs = Math.min(500 * attempt, 3000)
    const timer = setTimeout(() => {
      reconnectTimers.delete(sessionID)
      if (closed) return
      const stillListening = listeners.get(sessionID)
      if (!stillListening || stillListening.size === 0 || forwarded.has(sessionID)) return
      forwarded.add(sessionID)
      const after = cursors.get(sessionID) ?? 0
      void transport
        .subscribe(sessionID, after)
        .then(() => {
          reconnectAttempts.delete(sessionID)
        })
        .catch(() => {
          forwarded.delete(sessionID)
          scheduleReconnect(sessionID)
        })
    }, delayMs)
    reconnectTimers.set(sessionID, timer)
  }

  transport.onEvent((event) => {
    const prev = cursors.get(event.session_id) ?? 0
    if (event.seq > prev) cursors.set(event.session_id, event.seq)
    for (const listener of listeners.get(event.session_id) ?? []) listener(event)
  })

  transport.onStreamEnd?.((sessionID) => {
    forwarded.delete(sessionID)
    scheduleReconnect(sessionID)
  })

  const sessions = async (options?: { includeArchived?: boolean }) =>
    catalogToSummaries((await transport.request("session_catalog")) as EngineCatalogRow[], options)

  const snapshot = async (sessionID: string) =>
    snapshotToState((await transport.request("snapshot", { session_id: sessionID })) as EngineSnapshot)

  return {
    sessions,
    snapshot,
    /** Create one idle Session. The renderer draws the id the same way the
     * TUI does; the store adopts the string it is given. `protocol` is the
     * engine's current wire version (`miao_engine::PROTOCOL`). */
    async initialize(sessionID: string, title: string) {
      return transport.request("initialize", { session_id: sessionID, title, protocol: 2 })
    },
    /** Answer one pending approval with the engine's approve method. */
    async approve(sessionID: string, response: unknown) {
      return transport.request("approve", { session_id: sessionID, response })
    },
    /** Persist an approval decision for future matching tool requests. */
    async approvePersistent(sessionID: string, response: unknown) {
      return transport.request("approve_persistent", { session_id: sessionID, response })
    },
    /** Rename a Session (the TUI's /rename). */
    async rename(sessionID: string, title: string) {
      return transport.request("rename", { session_id: sessionID, title })
    },
    /** Answer one pending question (the TUI's ask flow). */
    async answer(sessionID: string, answer: { question_id: string; input_hash: string; answers: string[][] }) {
      return transport.request("answer_question", { session_id: sessionID, answer })
    },
    /** Reject one pending question without cancelling the owning Session. */
    async rejectQuestion(sessionID: string, rejection: { question_id: string; input_hash: string }) {
      return transport.request("reject_question", { session_id: sessionID, rejection })
    },
    /** Switch collaboration mode between Build and Plan. */
    async setMode(sessionID: string, mode: "build" | "plan") {
      return transport.request("mode", { session_id: sessionID, mode })
    },
    /** Toggle auto-approve on the running engine process. */
    async setAutoApprove(autoApprove: boolean) {
      return transport.request("auto_approve", { auto_approve: autoApprove })
    },
    /** Toggle OS process sandbox on the running engine process. */
    async setSandbox(enabled: boolean) {
      return transport.request("set_sandbox", { enabled })
    },
    /** Fork an idle Session's history into a new Session id. */
    async fork(sessionID: string, targetSessionID: string) {
      return transport.request("fork_session", { session_id: sessionID, target_session_id: targetSessionID })
    },
    /** Request context compaction at the next safe assistant boundary. */
    async compact(sessionID: string, focus?: string) {
      return transport.request("request_compact", focus ? { session_id: sessionID, focus } : { session_id: sessionID })
    },
    /** Read projected Session state (todos, goal, plan). */
    async state(sessionID: string) {
      return (await transport.request("state", { session_id: sessionID })) as EngineSessionStateDocument
    },
    /** Read workspace Git status for this Session. */
    async vcsStatus(sessionID: string) {
      return (await transport.request("vcs_status", { session_id: sessionID })) as EngineVcsStatus
    },
    /** Read working-tree unified diff against HEAD for one path. */
    async vcsDiff(sessionID: string, path: string) {
      return (await transport.request("vcs_diff", { session_id: sessionID, path })) as EngineVcsDiff
    },
    /** List Git worktrees for a repository checkout. */
    async worktrees(root: string) {
      return (await transport.request("worktrees", { root })) as EngineWorktree[]
    },
    /** Create an isolated Git worktree under `<root>/.miao-worktrees/<name>`. */
    async worktreeCreate(root: string, name: string) {
      return (await transport.request("worktree_create", { root, name })) as EngineWorktree
    },
    /** Remove an isolated Git worktree by name. */
    async worktreeRemove(root: string, name: string, force = false) {
      return (await transport.request("worktree_remove", { root, name, force })) as {
        removed: string
        migrated: number
      }
    },
    /** Read opt-in external coding-agent sync status and detected sources. */
    async externalSyncStatus(workspace?: string) {
      return (await transport.request(
        "external_sync_status",
        workspace ? { workspace } : {},
      )) as EngineExternalSyncStatus
    },
    /** Save opted-in external coding-agent sync preferences. */
    async externalSyncConfigure(input: {
      enabled: string[]
      autoSyncOnStartup?: boolean
      syncMemories?: boolean
      workspace?: string
    }) {
      return (await transport.request("external_sync_configure", {
        enabled: input.enabled,
        ...(input.autoSyncOnStartup !== undefined ? { auto_sync_on_startup: input.autoSyncOnStartup } : {}),
        ...(input.syncMemories !== undefined ? { sync_memories: input.syncMemories } : {}),
        ...(input.workspace ? { workspace: input.workspace } : {}),
      })) as EngineExternalSyncStatus
    },
    /** Run idempotent sync for opted-in (or explicitly selected) external tools. */
    async externalSyncRun(input?: { sources?: string[]; workspace?: string }) {
      return (await transport.request("external_sync_run", {
        ...(input?.sources ? { sources: input.sources } : {}),
        ...(input?.workspace ? { workspace: input.workspace } : {}),
      })) as EngineExternalSyncRunReport
    },
    /** List configured/installed external ACP agents and curated catalog. */
    async acpList() {
      return (await transport.request("acp_list", {})) as EngineAcpListResponse
    },
    /** Register or atomically install (with SHA-256 verification) an external ACP agent. */
    async acpAdd(input: {
      name: string
      command?: string[]
      url?: string
      sha256?: string
      version?: string
      binary_name?: string
      trust?: EngineAcpTrustTier
      description?: string
      auto_approve?: boolean
    }) {
      return (await transport.request("acp_add", input)) as EngineAcpAgentEntry
    },
    /** Remove a configured/installed external ACP agent. */
    async acpRemove(name: string) {
      return (await transport.request("acp_remove", { name })) as {
        name: string
        removed: boolean
      }
    },
    /** Probe an external ACP agent via `initialize` for honest capability flags. */
    async acpProbe(name: string, workspace?: string) {
      return (await transport.request("acp_probe", {
        name,
        ...(workspace ? { workspace } : {}),
      })) as EngineAcpProbeResult
    },
    /** Fetch official CLI subscription quota usage (e.g. `agy usage --json`). */
    async acpQuota(name: string, workspace?: string) {
      return (await transport.request("acp_quota", {
        name,
        ...(workspace ? { workspace } : {}),
      })) as EngineAcpQuotaResponse
    },
    /** Start an isolated external ACP prompt turn and return its `run_id`. */
    async acpRunStart(input: {
      name: string
      prompt: string
      workspace?: string
      ceiling?: "read_only" | "prompted" | "auto_approve"
      external_session_id?: string
      model?: string
      thought_level?: string
      attachments?: EngineAcpPromptAttachment[]
    }) {
      return (await transport.request("acp_run_start", {
        name: input.name,
        prompt: input.prompt,
        ...(input.workspace ? { workspace: input.workspace } : {}),
        ...(input.ceiling ? { ceiling: input.ceiling } : {}),
        ...(input.external_session_id ? { external_session_id: input.external_session_id } : {}),
        ...(input.model ? { model: input.model } : {}),
        ...(input.thought_level ? { thought_level: input.thought_level } : {}),
        ...(input.attachments?.length ? { attachments: input.attachments } : {}),
      })) as EngineAcpRunStartResponse
    },
    /** Poll live streaming status of an external ACP run. */
    async acpRunStatus(runId: string) {
      return (await transport.request("acp_run_status", { run_id: runId })) as EngineAcpRunStatus
    },
    /** Cancel a running external ACP turn and terminate its subprocess tree. */
    async acpRunCancel(runId: string) {
      return (await transport.request("acp_run_cancel", { run_id: runId })) as {
        run_id: string
        cancelled: boolean
      }
    },
    /** Move an idle Session's workspace Location to another directory or worktree. */
    async moveSession(sessionID: string, targetDirectory: string) {
      return transport.request("move_session", {
        session_id: sessionID,
        target_directory: targetDirectory,
      })
    },
    /** Read token & cost usage report for this Session. */
    async usage(sessionID: string) {
      return (await transport.request("usage", { session_id: sessionID })) as Record<string, unknown>
    },
    /** Read workspace-wide trailing hourly usage & spend rollup. */
    async usageHourly(hours = 24) {
      return (await transport.request("usage_hourly", { hours })) as EngineHourlyUsage
    },
    /** Read provider plan quota windows when available. */
    async quota() {
      return (await transport.request("quota")) as EnginePlanQuota
    },
    /** Read background jobs and subagent children for this Session. */
    async jobs(sessionID: string) {
      return (await transport.request("jobs", { session_id: sessionID })) as {
        jobs?: Array<Record<string, unknown>>
        subagents?: Array<Record<string, unknown>>
      }
    },
    /** Read delegated child sessions (named/continuable subagents) for this Session. */
    async children(sessionID: string) {
      const res = (await transport.request("session_children", { session_id: sessionID })) as {
        children?: EngineChildSession[]
        truncated?: boolean
      }
      return Array.isArray(res?.children) ? res.children : []
    },
    /** Read unresolved interrupted tool calls for this Session. */
    async recoveries(sessionID: string, after = "") {
      const res = (await transport.request("recoveries", { session_id: sessionID, after })) as {
        calls?: EngineRecoveryCall[]
        has_more?: boolean
      }
      return Array.isArray(res?.calls) ? res.calls : []
    },
    /** Resolve one interrupted tool call (retry or abandon), optionally resuming the Session. */
    async resolveRecovery(
      sessionID: string,
      callID: string,
      decision: "retry" | "abandon",
      resume = true,
    ) {
      return transport.request("resolve_recovery", {
        session_id: sessionID,
        call_id: callID,
        operation_id: `rec_${crypto.randomUUID().replaceAll("-", "").slice(0, 16)}`,
        decision,
        resume,
      })
    },
    /** Build a bounded durable recap for this Session without calling the model. */
    async recap(sessionID: string) {
      return (await transport.request("recap", { session_id: sessionID })) as {
        seq?: number
        text?: string
      }
    },
    /** Cancel one background job owned by this Session. */
    async cancelJob(sessionID: string, jobID: string) {
      return (await transport.request("cancel_job", {
        session_id: sessionID,
        job_id: jobID,
      })) as { accepted?: boolean }
    },
    /** Stop every running background job owned by this Session. */
    async stopAllJobs(sessionID: string) {
      return (await transport.request("stop_all_jobs", {
        session_id: sessionID,
      })) as { stopped?: string[] }
    },
    /** List pending steer/queue inputs waiting to be promoted into this Session. */
    async pendingInputs(sessionID: string) {
      const res = (await transport.request("pending_inputs", {
        session_id: sessionID,
        limit: 50,
      })) as { inputs?: EnginePendingInput[] } | EnginePendingInput[]
      if (Array.isArray(res)) return res
      return Array.isArray(res?.inputs) ? res.inputs : []
    },
    /** Edit one pending admitted input before it is promoted. */
    async editInput(sessionID: string, inputID: string, prompt: string) {
      return transport.request("edit_input", {
        session_id: sessionID,
        input_id: inputID,
        prompt,
      })
    },
    /** Cancel one pending admitted input before it is promoted. */
    async cancelInput(sessionID: string, inputID: string) {
      return transport.request("cancel_input", {
        session_id: sessionID,
        input_id: inputID,
      })
    },
    /** Run one shell command inside the Session's workspace. */
    async shell(sessionID: string, command: string, timeoutMs?: number) {
      return transport.request("shell", {
        session_id: sessionID,
        command,
        ...(timeoutMs !== undefined ? { timeout_ms: timeoutMs } : {}),
      })
    },
    /** Poll the status and captured output of an async shell invocation. */
    async shellStatus(sessionID: string, callID: string) {
      return (await transport.request("shell_status", {
        session_id: sessionID,
        call_id: callID,
      })) as {
        state?: string
        result?: {
          output?: string
          exit_code?: number
          duration_ms?: number
          reason?: string
          truncated?: boolean
        }
      }
    },
    /** Clear the Session's provider context (the TUI's /clear). */
    async clear(sessionID: string) {
      return transport.request("session_clear", { session_id: sessionID })
    },
    /** Read-only forge / Git remote metadata for the Session's workspace. */
    async repoInfo(sessionID: string) {
      return (await transport.request("repo_info", { session_id: sessionID })) as EngineRepoInfo
    },
    /** Read-only list of pull requests for the Session's repository. */
    async prList(sessionID: string, options?: { state?: "open" | "closed" | "all"; limit?: number }) {
      return (await transport.request("pr_list", {
        session_id: sessionID,
        ...(options?.state ? { state: options.state } : {}),
        ...(options?.limit !== undefined ? { limit: options.limit } : {}),
      })) as EnginePrListResponse
    },
    /** Read-only structured PR checks & reviews (defaults to current branch's open PR). */
    async prDetail(sessionID: string, number?: number) {
      return (await transport.request("pr_detail", {
        session_id: sessionID,
        ...(number !== undefined ? { number } : {}),
      })) as EnginePrDetailResponse
    },
    /** Resolved forge credential sources (without exposing token values) for the Session's host. */
    async repoAccounts(sessionID: string) {
      return (await transport.request("repo_accounts", {
        session_id: sessionID,
      })) as EngineRepoAccountsResponse
    },
    /** Open one pull request via the Rust engine forge client (requires resolved credential). */
    async prCreate(
      sessionID: string,
      input: { title: string; head: string; base: string; body?: string },
    ) {
      return (await transport.request("pr_create", {
        session_id: sessionID,
        title: input.title,
        head: input.head,
        base: input.base,
        ...(input.body !== undefined ? { body: input.body } : {}),
      })) as EnginePrCreateResponse
    },
    /** Post a comment on one pull request via the Rust engine forge client. */
    async prComment(sessionID: string, number: number, body: string) {
      return (await transport.request("pr_comment", {
        session_id: sessionID,
        number,
        body,
      })) as EnginePrCommentResponse
    },
    /** Merge one pull request via the Rust engine forge client after explicit operator confirmation. */
    async prMerge(sessionID: string, number: number, method: "merge" | "squash" | "rebase" = "squash") {
      return (await transport.request("pr_merge", {
        session_id: sessionID,
        number,
        method,
      })) as EnginePrMergeResponse
    },
    /** Close one pull request without merging via the Rust engine forge client. */
    async prClose(sessionID: string, number: number) {
      return (await transport.request("pr_close", {
        session_id: sessionID,
        number,
      })) as EnginePrCloseResponse
    },
    /** Execute one Session-scoped browser action through the resident Chrome pool. */
    async browserAction(sessionID: string, input: Record<string, unknown>) {
      return (await transport.request("browser_action", {
        session_id: sessionID,
        input,
      })) as Record<string, unknown>
    },
    /** Probe common loopback dev server ports concurrently via the engine. */
    async browserDetectPorts() {
      const res = (await transport.request("browser_detect_ports", {})) as {
        ports?: EngineDetectedDevPort[]
      }
      return Array.isArray(res?.ports) ? res.ports : []
    },
    /** Preview which files and conflicts a checkpoint revert to `boundarySeq` would touch. */
    async revertPreview(sessionID: string, boundarySeq: number) {
      return (await transport.request("revert_preview", {
        session_id: sessionID,
        boundary_seq: boundarySeq,
      })) as EngineRevertPreview
    },
    /** Stage a checkpoint revert (files and/or conversation history) at `boundarySeq`. */
    async revertStage(
      sessionID: string,
      input: { boundarySeq: number; files?: boolean; history?: boolean; force?: boolean },
    ) {
      return transport.request("revert_stage", {
        session_id: sessionID,
        boundary_seq: input.boundarySeq,
        files: input.files ?? true,
        history: input.history ?? true,
        force: input.force ?? false,
      })
    },
    /** Commit a staged checkpoint revert. */
    async revertCommit(sessionID: string) {
      return transport.request("revert_commit", { session_id: sessionID })
    },
    /** Discard any staged checkpoint revert without modifying history. */
    async revertClear(sessionID: string) {
      return transport.request("revert_clear", { session_id: sessionID })
    },
    /** Restore previously reverted conversation messages. */
    async unrevert(sessionID: string) {
      return transport.request("unrevert", { session_id: sessionID })
    },
    /** Pin or unpin a Session in the shared catalog. Pinning leaves `updated_at_ms` untouched. */
    async pin(sessionID: string, pinned: boolean) {
      return transport.request("pin", { session_id: sessionID, pinned })
    },
    /** Archive or restore a Session. Archiving changes no message, run or inbox row. */
    async archive(sessionID: string, archived: boolean) {
      return transport.request("archive", { session_id: sessionID, archived })
    },
    /** Delete everything the Session owns. Not a tombstone: the identity can be re-created. */
    async remove(sessionID: string) {
      return transport.request("remove", { session_id: sessionID })
    },
    /** The models the host can bind this Session to. */
    async modelCatalog() {
      return (await transport.request("model_catalog")) as EngineModelRow[]
    },
    /** All built-in & configured providers known to the engine, with connection state. */
    async providerCatalog() {
      const res = (await transport.request("provider_catalog")) as
        | { providers?: EngineProviderCatalogRow[] }
        | EngineProviderCatalogRow[]
      if (Array.isArray(res)) return res
      return Array.isArray(res?.providers) ? res.providers : []
    },
    /** Bind the Session's subsequent provider turns to one catalog identity. */
    async selectModel(
      sessionID: string,
      binding: { protocol: string; model: string; route_id?: string; variant?: string },
    ) {
      return transport.request("select_model", { session_id: sessionID, binding })
    },
    /** Stop the Session's active run. Idle is a no-op the engine accepts. */
    async cancel(sessionID: string) {
      return transport.request("cancel", { session_id: sessionID })
    },
    /** List durable schedules for one Session or across the entire workspace. */
    async crons(sessionID?: string, location?: string) {
      const raw = sessionID
        ? await transport.request("crons", { session_id: sessionID })
        : await transport.request("all_crons", location ? { location } : {})
      return Array.isArray(raw) ? (raw as EngineCronRow[]) : []
    },
    /** Schedule a durable operator-managed cron directly on an initialized Session. */
    async createCron(
      sessionID: string,
      input: { prompt: string; cron: string; recurring?: boolean; delivery?: "steer" | "queue" },
      name?: string,
    ) {
      return (await transport.request("create_cron", {
        session_id: sessionID,
        ...(name ? { name } : {}),
        input: {
          prompt: input.prompt,
          cron: input.cron,
          recurring: input.recurring ?? true,
          delivery: input.delivery ?? "queue",
        },
      })) as EngineCronRow
    },
    /** Edit a scheduled durable cron in place. */
    async changeCron(
      sessionID: string,
      change: { id: string; prompt?: string; cron?: string; recurring?: boolean; delivery?: "steer" | "queue" },
    ) {
      return (await transport.request("change_cron", { session_id: sessionID, change })) as EngineCronRow
    },
    /** Cancel a durable cron on its owning Session. */
    async cancelCron(sessionID: string, cronID: string) {
      return (await transport.request("cancel_cron", { session_id: sessionID, cron_id: cronID })) as {
        accepted?: boolean
      }
    },
    /** Start an interactive operator PTY terminal scoped to the Session's workspace. */
    async terminalStart(
      sessionID: string,
      options?: { argv?: string[]; cwd?: string; rows?: number; cols?: number },
    ) {
      return (await transport.request("terminal_start", {
        session_id: sessionID,
        ...(options?.argv ? { argv: options.argv } : {}),
        ...(options?.cwd ? { cwd: options.cwd } : {}),
        ...(options?.rows ? { rows: options.rows } : {}),
        ...(options?.cols ? { cols: options.cols } : {}),
      })) as EngineTerminalStartResult
    },
    /** List interactive PTY terminals owned by this Session. */
    async terminalList(sessionID: string) {
      const res = (await transport.request("terminal_list", { session_id: sessionID })) as {
        terminals?: EngineTerminalInfo[]
      }
      return Array.isArray(res?.terminals) ? res.terminals : []
    },
    /** Read incremental PTY output from a Session-owned terminal. */
    async terminalRead(sessionID: string, id: string, cursor?: number) {
      return (await transport.request("terminal_read", {
        session_id: sessionID,
        id,
        ...(cursor !== undefined ? { cursor } : {}),
      })) as EngineTerminalReadResult
    },
    /** Write input text/control sequences to a Session-owned PTY terminal. */
    async terminalWrite(sessionID: string, id: string, input: string) {
      return (await transport.request("terminal_write", {
        session_id: sessionID,
        id,
        input,
      })) as { id?: string; accepted?: boolean }
    },
    /** Resize a Session-owned PTY terminal. */
    async terminalResize(sessionID: string, id: string, rows: number, cols: number) {
      return (await transport.request("terminal_resize", {
        session_id: sessionID,
        id,
        rows,
        cols,
      })) as { id?: string; accepted?: boolean }
    },
    /** Stop and reap a Session-owned PTY terminal. */
    async terminalStop(sessionID: string, id: string) {
      return (await transport.request("terminal_stop", {
        session_id: sessionID,
        id,
      })) as EngineTerminalReadResult
    },
    /** Build a deterministic Proof-Carrying Delivery card for this Session. */
    async deliveryProof(sessionID: string) {
      return (await transport.request("delivery_proof", {
        session_id: sessionID,
      })) as EngineDeliveryProof
    },
    /** Launch 2–3 speculative competing branches forked from one Session into isolated Git worktrees. */
    async branchRaceStart(
      sessionID: string,
      input: { prompt: string; candidates: EngineRaceCandidateSpec[]; verifyCommand?: string },
    ) {
      return (await transport.request("branch_race_start", {
        session_id: sessionID,
        prompt: input.prompt,
        candidates: input.candidates,
        ...(input.verifyCommand?.trim() ? { verify_command: input.verifyCommand.trim() } : {}),
      })) as EngineRaceInfo
    },
    /** Read live status, diff stats, cache hit rate, and spend for all competing race candidates. */
    async branchRaceStatus(candidates: EngineRaceCandidateRef[]) {
      const res = (await transport.request("branch_race_status", { candidates })) as {
        candidates?: EngineRaceCandidateStatus[]
      }
      return Array.isArray(res?.candidates) ? res.candidates : []
    },
    /** Run a verification command inside one isolated race candidate's Git worktree. */
    async branchRaceVerify(worktreePath: string, command: string, timeoutMs?: number) {
      return (await transport.request("branch_race_verify", {
        worktree_path: worktreePath,
        command,
        ...(timeoutMs !== undefined ? { timeout_ms: timeoutMs } : {}),
      })) as EngineRaceVerifyResult
    },
    /** Apply the winning candidate's patch onto the parent workspace and clean up all race worktrees/sessions. */
    async branchRaceAdopt(input: {
      parentSessionId: string
      winnerSessionId: string
      winnerWorktreePath: string
      cleanupWorktrees: string[]
      cleanupSessions: string[]
    }) {
      return (await transport.request("branch_race_adopt", {
        parent_session_id: input.parentSessionId,
        winner_session_id: input.winnerSessionId,
        winner_worktree_path: input.winnerWorktreePath,
        cleanup_worktrees: input.cleanupWorktrees,
        cleanup_sessions: input.cleanupSessions,
      })) as EngineRaceAdoptResult
    },
    /** Cancel and discard an active or completed speculative race without modifying the parent checkout. */
    async branchRaceDiscard(input: {
      parentSessionId: string
      cleanupWorktrees: string[]
      cleanupSessions: string[]
    }) {
      return (await transport.request("branch_race_discard", {
        parent_session_id: input.parentSessionId,
        cleanup_worktrees: input.cleanupWorktrees,
        cleanup_sessions: input.cleanupSessions,
      })) as EngineRaceDiscardResult
    },
    /** Admit one durable prompt. The answer arrives as events on the
     * Session's stream; `resume` lets the runner promote it at the next safe
     * boundary, and delivery defaults to steer. */
    async admit(
      sessionID: string,
      prompt: string,
      attachments: Array<{ data: string; mime: string; metadata?: Record<string, unknown> }> = [],
      options?: { delivery?: "steer" | "queue" },
    ) {
      return transport.request("admit", {
        input: {
          session_id: sessionID,
          input_id: `in_${crypto.randomUUID().replaceAll("-", "").slice(0, 20)}`,
          prompt,
          ...(options?.delivery ? { delivery: options.delivery } : {}),
        },
        resume: true,
        attachments,
      })
    },
    /** Attach to one Session's ephemeral progress frames (deltas, notices). */
    subscribeProgress(sessionID: string, handler: (event: EngineProgress) => void) {
      const set = progressListeners.get(sessionID) ?? new Set()
      progressListeners.set(sessionID, set)
      set.add(handler)
      return () => set.delete(handler)
    },
    /** Attach to one Session's committed events, replaying from `after`. */
    async subscribe(sessionID: string, handler: (event: EngineEvent) => void, after = 0) {
      const set = listeners.get(sessionID) ?? new Set()
      listeners.set(sessionID, set)
      set.add(handler)
      // One transport stream per Session; later subscribers join the fan-out.
      // Release the underlying SSE connection when the last subscriber detaches
      // so browsers/WebView2 never exhaust their 6-connection HTTP/1.1 pool.
      const prevCursor = cursors.get(sessionID) ?? 0
      if (after > prevCursor) cursors.set(sessionID, after)
      clearReconnect(sessionID)
      if (!forwarded.has(sessionID)) {
        forwarded.add(sessionID)
        try {
          await transport.subscribe(sessionID, after)
          reconnectAttempts.delete(sessionID)
        } catch (error) {
          set.delete(handler)
          if (set.size === 0) {
            listeners.delete(sessionID)
            forwarded.delete(sessionID)
          }
          throw error
        }
      }
      return () => {
        set.delete(handler)
        if (set.size > 0) return
        listeners.delete(sessionID)
        clearReconnect(sessionID)
        reconnectAttempts.delete(sessionID)
        if (!forwarded.delete(sessionID)) return
        transport.unsubscribe?.(sessionID)
      }
    },
    /**
     * One Session's committed events from `after`, paged to the end.
     *
     * The engine answers at most 100 events per call, so a caller that wants the
     * whole tail asks until a short page arrives instead of assuming one call
     * returned everything.
     */
    async events(sessionID: string, after = 0) {
      const events: EngineEvent[] = []
      let cursor = after
      for (;;) {
        const page = (await transport.request("events", { session_id: sessionID, after: cursor })) as EngineEvent[]
        if (!Array.isArray(page)) throw new EngineSessionShapeError("events")
        for (const event of page) {
          if (event?.session_id !== sessionID || !Number.isSafeInteger(event.seq) || event.seq <= cursor)
            throw new EngineSessionShapeError("events")
          cursor = event.seq
          events.push(event)
        }
        if (page.length < EVENT_PAGE) return events
      }
    },
    async close() {
      closed = true
      for (const timer of reconnectTimers.values()) clearTimeout(timer)
      reconnectTimers.clear()
      reconnectAttempts.clear()
      cursors.clear()
      listeners.clear()
      progressListeners.clear()
      forwarded.clear()
      await transport.close()
    },
  }
}

export type EngineReader = ReturnType<typeof createEngineReader>

export type { EngineEvent, EngineSessionState, EngineSessionSummary }

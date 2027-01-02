import type {
  EngineAcpCapabilityAffordance,
  EngineAcpCapabilityViolation,
  EngineAcpConfigOption,
  EngineAcpContextUsage,
  EngineAcpListResponse,
  EngineAcpModelOption,
  EngineAcpPlanEntry,
  EngineAcpPlanQuota,
  EngineAcpQuotaBucket,
  EngineAcpToolCallSummary,
  EngineAcpTrustTier,
  EngineAcpTurnUsage,
} from "@miao/app"

export type AcpSelectableAgent = {
  id: string
  label: string
  description: string
  command: string[]
  trust: EngineAcpTrustTier
  available: boolean
  configured: boolean
}

export type AcpModelChoice = {
  id: string
  name: string
  description?: string
}

export type AcpAgentRuntimeMeta = {
  models: EngineAcpModelOption[]
  currentModel?: string
  configOptions: EngineAcpConfigOption[]
  tier?: string
  planQuota?: EngineAcpPlanQuota
  probedAt: number
}

export type AcpModelPreference = {
  model?: string
  thoughtLevel?: string
}

export type AcpTurnAttachment = {
  name: string
  mime: string
  previewUrl?: string
}

export type AcpChatTurn = {
  id: string
  prompt: string
  text: string
  state: "running" | "done" | "error" | "cancelled"
  toolCalls: EngineAcpToolCallSummary[]
  violations: EngineAcpCapabilityViolation[]
  attachments?: AcpTurnAttachment[]
  model?: string
  thoughtLevel?: string
  usage?: EngineAcpTurnUsage
  error?: string
  stderrTail?: string
  createdAt: number
}

export type AcpExternalSession = {
  id: string
  agentId: string
  agentLabel: string
  workspace?: string
  title: string
  updatedAt: number
  externalSessionId?: string
  model?: string
  thoughtLevel?: string
  tier?: string
  honestyMatrix?: EngineAcpCapabilityAffordance[]
  effectivePermission?: "read_only" | "prompted" | "auto_approve"
  contextUsage?: EngineAcpContextUsage
  plan?: EngineAcpPlanEntry[]
  turns: AcpChatTurn[]
}

export type AcpSessionUsageSummary = {
  turns: number
  toolCalls: number
  inputTokens: number
  outputTokens: number
  cachedReadTokens: number
  thoughtTokens: number
  totalTokens: number
  cacheHitRatio?: number
  contextUsage?: EngineAcpContextUsage
  byModel: Array<{
    model: string
    turns: number
    tokens: number
  }>
}

const STORAGE_KEY = "miao.desktop.acpSessions.v1"
const PREFS_STORAGE_KEY = "miao.desktop.acpModelPrefs.v1"
const MAX_STORED_SESSIONS = 24
const MAX_STORED_TURNS_PER_SESSION = 40

export function guardrailToAcpCeiling(tier: "ask" | "assist" | "full" | "plan"): "read_only" | "prompted" | "auto_approve" {
  if (tier === "plan") return "read_only"
  if (tier === "full") return "auto_approve"
  return "prompted"
}

export function buildSelectableAcpAgents(data: EngineAcpListResponse | undefined): AcpSelectableAgent[] {
  if (!data) return []
  const byId = new Map<string, AcpSelectableAgent>()

  for (const agent of data.agents) {
    const cat = data.catalog.find((c) => c.id === agent.name)
    byId.set(agent.name, {
      id: agent.name,
      label: cat?.name ?? agent.name,
      description: agent.description ?? cat?.description ?? agent.command.join(" "),
      command: agent.command,
      trust: agent.trust,
      available: agent.available_on_path || agent.installed,
      configured: true,
    })
  }

  for (const cat of data.catalog) {
    if (byId.has(cat.id)) continue
    byId.set(cat.id, {
      id: cat.id,
      label: cat.name,
      description: cat.description,
      command: cat.command,
      trust: cat.trust,
      available: Boolean(cat.available_on_path),
      configured: false,
    })
  }

  return Array.from(byId.values()).sort((a, b) => {
    if (a.available !== b.available) return a.available ? -1 : 1
    if (a.configured !== b.configured) return a.configured ? -1 : 1
    return a.label.localeCompare(b.label)
  })
}

export function createAcpExternalSession(
  agent: AcpSelectableAgent,
  prompt: string,
  workspace?: string,
  initial?: { model?: string; thoughtLevel?: string; tier?: string; fallbackTitle?: string },
): AcpExternalSession {
  const cleanTitle = prompt.replace(/\s+/g, " ").trim().slice(0, 60) || initial?.fallbackTitle || agent.label
  return {
    id: `acp_${crypto.randomUUID().replaceAll("-", "").slice(0, 20)}`,
    agentId: agent.id,
    agentLabel: agent.label,
    workspace,
    title: cleanTitle,
    updatedAt: Date.now(),
    model: initial?.model,
    thoughtLevel: initial?.thoughtLevel,
    tier: initial?.tier,
    turns: [],
  }
}

export function extractAcpModelChoices(meta: AcpAgentRuntimeMeta | undefined): {
  choices: AcpModelChoice[]
  currentModel?: string
  thoughtOption?: EngineAcpConfigOption
  tier?: string
} {
  if (!meta) return { choices: [] }
  const modelConfig = meta.configOptions.find(
    (opt) => opt.category?.toLowerCase() === "model" || opt.id.toLowerCase() === "model",
  )
  const thoughtOption = meta.configOptions.find(
    (opt) => opt.category?.toLowerCase() === "thought_level" || opt.id.toLowerCase() === "thought_level",
  )
  if (modelConfig && modelConfig.options.length > 0) {
    return {
      choices: modelConfig.options.map((opt) => ({
        id: opt.value,
        name: opt.name,
        description: opt.description,
      })),
      currentModel: modelConfig.current_value ?? meta.currentModel,
      thoughtOption: thoughtOption && thoughtOption.options.length > 0 ? thoughtOption : undefined,
      tier: meta.tier,
    }
  }
  return {
    choices: meta.models.map((item) => ({
      id: item.id,
      name: item.name,
      description: item.description,
    })),
    currentModel: meta.currentModel,
    thoughtOption: thoughtOption && thoughtOption.options.length > 0 ? thoughtOption : undefined,
    tier: meta.tier,
  }
}

export function resolveAcpModelLabel(modelId: string | undefined, choices: AcpModelChoice[]): string | undefined {
  if (!modelId) return undefined
  const matched = choices.find((item) => item.id === modelId)
  return matched?.name ?? modelId
}

export function resolveAcpThoughtLabel(
  value: string | undefined,
  thoughtOption: EngineAcpConfigOption | undefined,
): string | undefined {
  if (!value) return undefined
  const matched = thoughtOption?.options.find((item) => item.value === value)
  return matched?.name ?? value
}

export function summarizeAcpSessionUsage(session: AcpExternalSession | undefined): AcpSessionUsageSummary {
  if (!session) {
    return {
      turns: 0,
      toolCalls: 0,
      inputTokens: 0,
      outputTokens: 0,
      cachedReadTokens: 0,
      thoughtTokens: 0,
      totalTokens: 0,
      byModel: [],
    }
  }
  let toolCalls = 0
  let inputTokens = 0
  let outputTokens = 0
  let cachedReadTokens = 0
  let thoughtTokens = 0
  let totalTokens = 0
  const modelMap = new Map<string, { turns: number; tokens: number }>()

  for (const turn of session.turns) {
    toolCalls += turn.toolCalls.length
    const u = turn.usage
    if (u) {
      inputTokens += u.input_tokens || 0
      outputTokens += u.output_tokens || 0
      cachedReadTokens += u.cached_read_tokens || 0
      thoughtTokens += u.thought_tokens || 0
      totalTokens += u.total_tokens || 0
    }
    const modelKey = turn.model || session.model || session.agentLabel
    const entry = modelMap.get(modelKey) ?? { turns: 0, tokens: 0 }
    entry.turns += 1
    entry.tokens += u?.total_tokens ?? 0
    modelMap.set(modelKey, entry)
  }

  const cacheHitRatio =
    inputTokens > 0 && cachedReadTokens > 0 ? Math.min(1, cachedReadTokens / inputTokens) : undefined

  return {
    turns: session.turns.length,
    toolCalls,
    inputTokens,
    outputTokens,
    cachedReadTokens,
    thoughtTokens,
    totalTokens,
    cacheHitRatio,
    contextUsage: session.contextUsage,
    byModel: Array.from(modelMap.entries()).map(([model, stats]) => ({
      model,
      turns: stats.turns,
      tokens: stats.tokens,
    })),
  }
}

export function formatAcpQuotaBucketLabel(bucket: EngineAcpQuotaBucket, isZh: boolean): string {
  const win = bucket.window?.toLowerCase()
  if (win === "5h") return isZh ? "5 小时额度剩余" : "5-hour limit remaining"
  if (win === "weekly") return isZh ? "每周额度剩余" : "Weekly limit remaining"
  if (win === "daily") return isZh ? "每日额度剩余" : "Daily limit remaining"
  if (isZh) {
    if (/five\s*hour/i.test(bucket.name)) return "5 小时额度剩余"
    if (/weekly/i.test(bucket.name)) return "每周额度剩余"
  }
  return bucket.name
}

export function formatAcpQuotaReset(
  resetTimeIso: string | undefined,
  isZh: boolean,
  nowMs = Date.now(),
): string | undefined {
  if (!resetTimeIso) return undefined
  const targetMs = Date.parse(resetTimeIso)
  if (!Number.isFinite(targetMs)) return undefined
  const leftSec = Math.max(0, Math.floor((targetMs - nowMs) / 1000))
  if (leftSec === 0) return isZh ? "即将刷新" : "Refreshes now"
  if (leftSec < 60) return isZh ? `${leftSec}s 后刷新` : `Refreshes in ${leftSec}s`
  if (leftSec < 3600) {
    const mins = Math.floor(leftSec / 60)
    return isZh ? `${mins}m 后刷新` : `Refreshes in ${mins}m`
  }
  if (leftSec < 86400) {
    const hrs = Math.floor(leftSec / 3600)
    const mins = Math.floor((leftSec % 3600) / 60)
    return isZh ? `${hrs}h ${mins}m 后刷新` : `Refreshes in ${hrs}h ${mins}m`
  }
  const days = Math.floor(leftSec / 86400)
  const hrs = Math.floor((leftSec % 86400) / 3600)
  if (hrs > 0) return isZh ? `${days}d ${hrs}h 后刷新` : `Refreshes in ${days}d ${hrs}h`
  return isZh ? `${days}d 后刷新` : `Refreshes in ${days}d`
}

export function loadAcpModelPrefs(): Record<string, AcpModelPreference> {
  if (typeof localStorage !== "object") return {}
  try {
    const raw = localStorage.getItem(PREFS_STORAGE_KEY)
    if (!raw) return {}
    const parsed = JSON.parse(raw)
    if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) return {}
    return parsed as Record<string, AcpModelPreference>
  } catch {
    return {}
  }
}

export function saveAcpModelPrefs(prefs: Record<string, AcpModelPreference>): void {
  if (typeof localStorage !== "object") return
  try {
    localStorage.setItem(PREFS_STORAGE_KEY, JSON.stringify(prefs))
  } catch {
    // Ignore storage quota errors cleanly.
  }
}

export function loadAcpExternalSessions(): AcpExternalSession[] {
  if (typeof localStorage !== "object") return []
  try {
    const raw = localStorage.getItem(STORAGE_KEY)
    if (!raw) return []
    const parsed = JSON.parse(raw)
    if (!Array.isArray(parsed)) return []
    return parsed
      .filter((item): item is AcpExternalSession => {
        return (
          typeof item === "object" &&
          item !== null &&
          typeof item.id === "string" &&
          item.id.startsWith("acp_") &&
          typeof item.agentId === "string" &&
          Array.isArray(item.turns)
        )
      })
      .map((item) => ({
        ...item,
        turns: item.turns.map((turn) =>
          turn.state === "running"
            ? { ...turn, state: "cancelled" as const, error: turn.error ?? "Interrupted before completion" }
            : turn,
        ),
      }))
      .slice(0, MAX_STORED_SESSIONS)
  } catch {
    return []
  }
}

export function saveAcpExternalSessions(list: AcpExternalSession[]): void {
  if (typeof localStorage !== "object") return
  try {
    const bounded = list.slice(0, MAX_STORED_SESSIONS).map((session) => ({
      ...session,
      turns: session.turns.slice(-MAX_STORED_TURNS_PER_SESSION).map((turn) =>
        turn.attachments?.length
          ? {
              ...turn,
              attachments: turn.attachments.map(({ name, mime }) => ({ name, mime })),
            }
          : turn,
      ),
    }))
    localStorage.setItem(STORAGE_KEY, JSON.stringify(bounded))
  } catch {
    // Ignore storage quota errors cleanly.
  }
}

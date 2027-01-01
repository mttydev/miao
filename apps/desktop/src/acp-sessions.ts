import type {
  EngineAcpCapabilityAffordance,
  EngineAcpCapabilityViolation,
  EngineAcpListResponse,
  EngineAcpToolCallSummary,
  EngineAcpTrustTier,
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

export type AcpChatTurn = {
  id: string
  prompt: string
  text: string
  state: "running" | "done" | "error" | "cancelled"
  toolCalls: EngineAcpToolCallSummary[]
  violations: EngineAcpCapabilityViolation[]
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
  honestyMatrix?: EngineAcpCapabilityAffordance[]
  effectivePermission?: "read_only" | "prompted" | "auto_approve"
  turns: AcpChatTurn[]
}

const STORAGE_KEY = "miao.desktop.acpSessions.v1"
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

export function createAcpExternalSession(agent: AcpSelectableAgent, prompt: string, workspace?: string): AcpExternalSession {
  const cleanTitle = prompt.replace(/\s+/g, " ").trim().slice(0, 60) || agent.label
  return {
    id: `acp_${crypto.randomUUID().replaceAll("-", "").slice(0, 20)}`,
    agentId: agent.id,
    agentLabel: agent.label,
    workspace,
    title: cleanTitle,
    updatedAt: Date.now(),
    turns: [],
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
      turns: session.turns.slice(-MAX_STORED_TURNS_PER_SESSION),
    }))
    localStorage.setItem(STORAGE_KEY, JSON.stringify(bounded))
  } catch {
    // Ignore storage quota errors cleanly.
  }
}

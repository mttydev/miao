import type { EngineChildSession } from "@miao/app"

export type SubagentCardItem = {
  sessionId: string
  title: string
  description?: string
  agent?: string
  status: "busy" | "stalled" | "idle"
  explore: boolean
  background: boolean
  messageCount: number
  totalTokens: number
  recentTools: Array<{ name: string; state?: string }>
}

/**
 * Merges structured `session_children` rows with any fallback entries from
 * `jobs.subagents`, deduplicated by session ID and ordered busy-first.
 */
export function buildSubagentCards(
  children: readonly EngineChildSession[] | undefined,
  fallbackSubagents?: readonly Record<string, unknown>[],
): SubagentCardItem[] {
  const byId = new Map<string, SubagentCardItem>()

  for (const child of children ?? []) {
    if (!child.session_id) continue
    const isBusy = (child.status ?? "").toLowerCase() === "busy" || child.run?.state === "running"
    const status: SubagentCardItem["status"] = child.stalled ? "stalled" : isBusy ? "busy" : "idle"
    const totalTokens =
      (child.tokens?.input ?? 0) + (child.tokens?.output ?? 0) + (child.tokens?.cached ?? 0)
    const recentTools = (child.tools ?? [])
      .filter((t): t is { name: string; state?: string } => typeof t?.name === "string" && t.name.length > 0)
      .slice(-3)
    byId.set(child.session_id, {
      sessionId: child.session_id,
      title: (child.title || child.description || child.agent || child.session_id).trim(),
      description: child.description?.trim() || undefined,
      agent: child.agent?.trim() || undefined,
      status,
      explore: Boolean(child.explore),
      background: Boolean(child.background),
      messageCount: child.message_count ?? 0,
      totalTokens,
      recentTools,
    })
  }

  for (const sub of fallbackSubagents ?? []) {
    const sid = String(sub.session_id ?? sub.id ?? "").trim()
    if (!sid || byId.has(sid)) continue
    const rawState = String(sub.state ?? sub.status ?? "idle").toLowerCase()
    const isBusy = !["completed", "done", "failed", "cancelled", "canceled", "stopped", "exited", "idle"].includes(
      rawState,
    )
    byId.set(sid, {
      sessionId: sid,
      title: String(sub.title ?? sub.description ?? sid).trim(),
      description: typeof sub.description === "string" ? sub.description.trim() : undefined,
      agent: typeof sub.agent === "string" ? sub.agent.trim() : undefined,
      status: isBusy ? "busy" : "idle",
      explore: Boolean(sub.explore),
      background: Boolean(sub.background),
      messageCount: typeof sub.message_count === "number" ? sub.message_count : 0,
      totalTokens: 0,
      recentTools: [],
    })
  }

  const order: Record<SubagentCardItem["status"], number> = { busy: 0, stalled: 1, idle: 2 }
  return [...byId.values()].sort((a, b) => order[a.status] - order[b.status])
}

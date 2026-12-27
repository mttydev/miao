import type { EngineSessionSummary } from "@miao/app"
import { resolveSessionDisplayTitle } from "./session-list"

export type NeedsYouKind = "approval" | "question" | "failed" | "finished"

export type NeedsYouItem = {
  sessionId: string
  session: EngineSessionSummary
  title: string
  kind: NeedsYouKind
  updatedAt: number
}

const KIND_PRIORITY: Record<NeedsYouKind, number> = {
  approval: 0,
  question: 1,
  failed: 2,
  finished: 3,
}

function classifyNeedsYouKind(
  session: EngineSessionSummary,
  selectedId: string | undefined,
  selectedStatus: "idle" | "running" | "approval" | "question" | "failed" | undefined,
  finishedIds: ReadonlySet<string>,
): NeedsYouKind | undefined {
  if (session.id === selectedId) {
    if (selectedStatus === "approval") return "approval"
    if (selectedStatus === "question") return "question"
    if (selectedStatus === "failed") return "failed"
  }
  if (finishedIds.has(session.id)) return "finished"
  return undefined
}

export function collectNeedsYouItems(input: {
  sessions: ReadonlyArray<EngineSessionSummary>
  selectedId?: string
  selectedStatus?: "idle" | "running" | "approval" | "question" | "failed"
  finishedIds: ReadonlySet<string>
  fallbackTitle: string
}): NeedsYouItem[] {
  const byId = new Map<string, NeedsYouItem>()

  for (const session of input.sessions) {
    if (session.archived) continue
    const kind = classifyNeedsYouKind(session, input.selectedId, input.selectedStatus, input.finishedIds)
    if (!kind) continue
    byId.set(session.id, {
      sessionId: session.id,
      session,
      title: resolveSessionDisplayTitle(session.title, session.preview, input.fallbackTitle),
      kind,
      updatedAt: session.updatedAt,
    })
  }

  return Array.from(byId.values()).sort((a, b) => {
    const priorityDiff = KIND_PRIORITY[a.kind] - KIND_PRIORITY[b.kind]
    if (priorityDiff !== 0) return priorityDiff
    return b.updatedAt - a.updatedAt
  })
}

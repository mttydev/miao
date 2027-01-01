import type { EngineEvent } from "@miao/app"

export type AttachmentPreview = {
  mime: string
  data: string
  name?: string
}

export type ToolCallEntry = {
  id: string
  seq: number
  tool: string
  resource: string
  input?: unknown
  output?: string
  isError: boolean
  status: "running" | "done" | "error"
  kind: "terminal" | "edit" | "read" | "search" | "other"
}

export type TimelineItem =
  | {
      kind: "user"
      id: string
      seq: number
      text: string
      attachments: AttachmentPreview[]
      recordedAt?: number
    }
  | {
      kind: "thinking"
      id: string
      seq: number
      text: string
    }
  | {
      kind: "assistant"
      id: string
      seq: number
      text: string
      recordedAt?: number
    }
  | {
      kind: "toolGroup"
      id: string
      seq: number
      calls: ToolCallEntry[]
    }
  | {
      kind: "failure"
      id: string
      seq: number
      reason: string
    }

export type PendingApproval = {
  requestId: string
  inputHash: string
  policyRevision: string
  tool: string
  resource: string
  input: unknown
  matcher?: unknown
  expiresAtMs?: number
}

export type QuestionOption = {
  label: string
  description?: string
}

export type QuestionItem = {
  question: string
  header?: string
  multiple?: boolean
  options: QuestionOption[]
}

export type PendingQuestion = {
  questionId: string
  inputHash: string
  questions: QuestionItem[]
}

export type SessionArtifact = {
  path: string
  action: "edited" | "read" | "referenced"
  lastSeq: number
}

export type SessionContextUsage = {
  tokens: number
  window?: number
  cacheHitRatio?: number
  parts: Array<{ kind: string; tokens: number }>
  model?: string
  route?: string
}

export type DerivedSessionView = {
  timeline: TimelineItem[]
  pendingApprovals: PendingApproval[]
  pendingQuestions: PendingQuestion[]
  activeTools: ToolCallEntry[]
  artifacts: SessionArtifact[]
  running: boolean
  status: "running" | "approval" | "question" | "failed" | "idle"
  retryNotice?: { attempt: number; reason: string }
  model?: string
  agent?: string
  stateRevision: number
  vcsDirtySignal: number
  usageRevision: number
  latestContext?: SessionContextUsage
}

function classifyTool(tool: string): ToolCallEntry["kind"] {
  const lower = tool.toLowerCase()
  if (lower.includes("bash") || lower.includes("shell") || lower.includes("exec") || lower.includes("command") || lower === "run") {
    return "terminal"
  }
  if (lower.includes("write") || lower.includes("edit") || lower.includes("patch") || lower.includes("replace") || lower.includes("apply")) {
    return "edit"
  }
  if (lower.includes("read") || lower.includes("view") || lower.includes("cat") || lower.includes("stat")) {
    return "read"
  }
  if (lower.includes("grep") || lower.includes("search") || lower.includes("find") || lower.includes("glob") || lower.includes("list")) {
    return "search"
  }
  return "other"
}

function extractResource(tool: string, input: unknown, fallback = ""): string {
  if (fallback) return fallback
  if (typeof input !== "object" || input === null) return ""
  const record = input as Record<string, unknown>
  for (const key of ["command", "cmd", "path", "file_path", "filePath", "target", "pattern", "query", "url"]) {
    const value = record[key]
    if (typeof value === "string" && value.trim()) return value.trim()
  }
  if (tool.toLowerCase().includes("bash") && typeof record.script === "string") return record.script.trim()
  return ""
}

function extractToolResultText(content: unknown): string {
  if (typeof content === "string") return content
  if (Array.isArray(content)) {
    return content
      .map((inner) => {
        if (typeof inner === "string") return inner
        if (typeof inner === "object" && inner !== null) {
          const rec = inner as { type?: string; text?: string }
          if (rec.type === "text" && typeof rec.text === "string") return rec.text
        }
        return ""
      })
      .filter(Boolean)
      .join("\n")
  }
  if (typeof content === "object" && content !== null) {
    return JSON.stringify(content, null, 2)
  }
  return ""
}

function looksLikePath(candidate: string): boolean {
  if (!candidate || candidate.length > 260) return false
  if (candidate.includes("\n") || candidate.startsWith("http://") || candidate.startsWith("https://")) return false
  return candidate.includes("/") || candidate.includes("\\") || /\.[a-z0-9]{1,8}$/i.test(candidate)
}

function extractAttachments(parts: unknown[]): AttachmentPreview[] {
  const out: AttachmentPreview[] = []
  for (const part of parts) {
    if (typeof part !== "object" || part === null) continue
    const rec = part as Record<string, unknown>
    if ((rec.type === "image" || rec.type === "file") && typeof rec.data === "string" && typeof rec.mime === "string") {
      const metadata = typeof rec.metadata === "object" && rec.metadata !== null ? (rec.metadata as Record<string, unknown>) : undefined
      out.push({
        mime: rec.mime,
        data: rec.data,
        name: typeof metadata?.name === "string" ? metadata.name : undefined,
      })
    }
  }
  return out
}

export function deriveSessionView(events: EngineEvent[]): DerivedSessionView {
  let inSeqOrder = true
  for (let index = 1; index < events.length; index++) {
    if (events[index].seq < events[index - 1].seq) {
      inSeqOrder = false
      break
    }
  }
  // Engine events arrive append-only in practice; skip the copy and the
  // O(n log n) sort when the input is already ordered.
  const sorted = inSeqOrder ? events : [...events].sort((a, b) => a.seq - b.seq)
  const rawItems: Array<TimelineItem | { kind: "tool"; call: ToolCallEntry }> = []
  const callById = new Map<string, ToolCallEntry>()
  const approvals = new Map<string, PendingApproval>()
  const resolvedApprovals = new Set<string>()
  const questions = new Map<string, PendingQuestion>()
  const resolvedQuestions = new Set<string>()
  const artifacts = new Map<string, SessionArtifact>()
  const revertedRanges: Array<{ fromSeq: number; untilSeq: number }> = []

  let model: string | undefined
  let agent: string | undefined
  let isRunning = false
  let retryNotice: DerivedSessionView["retryNotice"]
  let lastAssistantSeq = 0
  let stateRevision = 0
  let vcsDirtySignal = 0
  let usageRevision = 0
  let latestContext: SessionContextUsage | undefined

  const recordArtifact = (path: string, action: SessionArtifact["action"], seq: number) => {
    const trimmed = path.trim()
    if (!looksLikePath(trimmed)) return
    const existing = artifacts.get(trimmed)
    const nextAction =
      existing?.action === "edited" || action === "edited"
        ? "edited"
        : existing?.action === "read" || action === "read"
          ? "read"
          : "referenced"
    artifacts.set(trimmed, { path: trimmed, action: nextAction, lastSeq: seq })
  }

  for (const event of sorted) {
    const data = (event.data ?? {}) as Record<string, unknown>
    const recordedAt = typeof event.recorded_at_ms === "number" ? event.recorded_at_ms : undefined

    if (event.kind === "revert.committed") {
      vcsDirtySignal = event.seq
      const scope = typeof data.scope === "string" ? data.scope : "both"
      const boundary = typeof data.boundary_seq === "number" ? data.boundary_seq : undefined
      if (boundary !== undefined && scope !== "files") {
        revertedRanges.push({ fromSeq: boundary, untilSeq: event.seq })
      }
      continue
    }

    if (event.kind === "session.unreverted") {
      revertedRanges.length = 0
      continue
    }

    if (event.kind === "run.started") {
      isRunning = true
      retryNotice = undefined
      continue
    }

    if (event.kind === "provider.retry") {
      const attempt = typeof data.attempt === "number" ? data.attempt : 1
      const reason = typeof data.reason === "string" ? data.reason.trim() : ""
      if (reason) retryNotice = { attempt, reason }
      continue
    }

    if (event.kind === "provider.started") {
      retryNotice = undefined
      continue
    }

    if (event.kind === "run.finished" || event.kind === "stop") {
      isRunning = false
      retryNotice = undefined
      vcsDirtySignal = event.seq
      usageRevision = event.seq
      const reason = typeof data.reason === "string" ? data.reason : ""
      const detail = typeof data.message === "string" ? data.message.trim() : ""
      if (event.kind === "run.finished" && reason && reason !== "completed" && reason !== "cancelled" && reason !== "interrupted") {
        rawItems.push({ kind: "failure", id: `fail_${event.seq}`, seq: event.seq, reason: detail || reason })
      }
      continue
    }

    if (event.kind === "stop_failure") {
      isRunning = false
      const message = typeof data.message === "string" ? data.message.trim() : ""
      if (!message) continue
      const last = rawItems[rawItems.length - 1]
      if (last && last.kind === "failure" && (last.reason === "failed" || last.reason === "error")) {
        last.reason = message
        continue
      }
      rawItems.push({ kind: "failure", id: `fail_${event.seq}`, seq: event.seq, reason: message })
      continue
    }

    if (event.kind === "usage" || event.kind === "run.usage") {
      usageRevision = event.seq
      if (event.kind === "usage") {
        const usageObj = (data.usage ?? {}) as Record<string, unknown>
        const tokens =
          typeof data.context_tokens === "number"
            ? data.context_tokens
            : typeof usageObj.inputTokens === "number"
              ? usageObj.inputTokens
              : 0
        const window = typeof data.context_window === "number" ? data.context_window : undefined
        const cache = (data.cache ?? {}) as Record<string, unknown>
        const cacheHitRatio = typeof cache.hitRatio === "number" ? cache.hitRatio : undefined
        const contextParts = (data.context_parts ?? {}) as { parts?: unknown[] }
        const parts = Array.isArray(contextParts.parts)
          ? contextParts.parts
              .filter((item): item is Record<string, unknown> => typeof item === "object" && item !== null)
              .map((item) => ({
                kind: String(item.kind ?? ""),
                tokens: typeof item.tokens === "number" ? item.tokens : 0,
              }))
              .filter((item) => item.kind.length > 0 && item.tokens > 0)
          : []
        if (tokens > 0 || window) {
          latestContext = {
            tokens,
            window,
            cacheHitRatio,
            parts,
            model: typeof data.model === "string" ? data.model : undefined,
            route: typeof data.route === "string" ? data.route : undefined,
          }
        }
      }
      continue
    }

    if (event.kind === "session.state.updated") {
      stateRevision = event.seq
      continue
    }

    if (event.kind === "assistant.identity") {
      const provider = data.provider as { model?: string } | undefined
      if (typeof provider?.model === "string") model = provider.model
      if (typeof data.agent === "string") agent = data.agent
      continue
    }

    if (event.kind === "approval.requested") {
      const requestId = String(data.request_id ?? "")
      if (requestId && !resolvedApprovals.has(requestId)) {
        approvals.set(requestId, {
          requestId,
          inputHash: String(data.input_hash ?? ""),
          policyRevision: String(data.policy_revision ?? ""),
          tool: String(data.tool ?? "tool"),
          resource: String(data.resource ?? ""),
          input: data.input,
          matcher: data.matcher,
          expiresAtMs: typeof data.expires_at_ms === "number" ? data.expires_at_ms : undefined,
        })
      }
      continue
    }

    if (event.kind === "approval.resolved") {
      const requestId = String(data.request_id ?? "")
      if (requestId) {
        resolvedApprovals.add(requestId)
        approvals.delete(requestId)
      }
      continue
    }

    if (event.kind === "question.requested") {
      const questionId = String(data.question_id ?? "")
      if (questionId && !resolvedQuestions.has(questionId)) {
        const inputObj = (data.input ?? {}) as { questions?: unknown[] }
        const rawQuestions = Array.isArray(inputObj.questions) ? inputObj.questions : []
        const parsed: QuestionItem[] = rawQuestions.map((item) => {
          const rec = (item ?? {}) as Record<string, unknown>
          const rawOptions = Array.isArray(rec.options) ? rec.options : []
          return {
            question: String(rec.question ?? ""),
            header: typeof rec.header === "string" ? rec.header : undefined,
            multiple: rec.multiple === true || rec.is_multi_select === true,
            options: rawOptions
              .map((opt) => {
                const o = (opt ?? {}) as Record<string, unknown>
                return {
                  label: String(o.label ?? ""),
                  description: typeof o.description === "string" ? o.description : undefined,
                }
              })
              .filter((opt) => opt.label.length > 0),
          }
        })
        questions.set(questionId, {
          questionId,
          inputHash: String(data.input_hash ?? ""),
          questions: parsed,
        })
      }
      continue
    }

    if (event.kind === "question.resolved") {
      const questionId = String(data.question_id ?? "")
      if (questionId) {
        resolvedQuestions.add(questionId)
        questions.delete(questionId)
      }
      continue
    }

    if (event.kind === "input.promoted") {
      const prompt = typeof data.prompt === "string" ? data.prompt : ""
      const rawAttachments = Array.isArray(data.attachments) ? data.attachments : []
      const attachments: AttachmentPreview[] = rawAttachments
        .filter((item): item is Record<string, unknown> => typeof item === "object" && item !== null)
        .filter((item) => typeof item.data === "string" && typeof item.mime === "string")
        .map((item) => ({
          data: String(item.data),
          mime: String(item.mime),
          name:
            typeof (item.metadata as Record<string, unknown> | undefined)?.name === "string"
              ? String((item.metadata as Record<string, unknown>).name)
              : undefined,
        }))
      if (prompt || attachments.length > 0) {
        rawItems.push({
          kind: "user",
          id: `user_${event.seq}`,
          seq: event.seq,
          text: prompt,
          attachments,
          recordedAt,
        })
      }
      continue
    }

    if (event.kind === "tool.started" || event.kind === "tool.planned" || event.kind === "tool.dispatched") {
      retryNotice = undefined
      const callId = String(data.call_id ?? data.tool_use_id ?? `call_${event.seq}`)
      const toolName = String(data.tool ?? data.name ?? "tool")
      const resource = extractResource(toolName, data.input, String(data.resource ?? ""))
      const toolKind = classifyTool(toolName)
      const existing = callById.get(callId)
      if (existing) {
        existing.status = "running"
        if (!existing.resource && resource) existing.resource = resource
        if (existing.input === undefined && data.input !== undefined) existing.input = data.input
      } else {
        const entry: ToolCallEntry = {
          id: callId,
          seq: event.seq,
          tool: toolName,
          resource,
          input: data.input,
          isError: false,
          status: "running",
          kind: toolKind,
        }
        callById.set(callId, entry)
        rawItems.push({ kind: "tool", call: entry })
      }
      if (toolKind === "edit") {
        recordArtifact(resource, "edited", event.seq)
        vcsDirtySignal = event.seq
      } else if (toolKind === "read") {
        recordArtifact(resource, "read", event.seq)
      }
      continue
    }

    if (event.kind === "tool.completed") {
      const callId = String(data.call_id ?? data.tool_use_id ?? "")
      const existing = callId ? callById.get(callId) : undefined
      const isError = data.error === true || data.is_error === true || data.status === "error" || data.status === "failed"
      const output = extractToolResultText(data.output ?? data.result ?? data.content)
      if (existing) {
        existing.status = isError ? "error" : "done"
        existing.isError = isError
        if (output) existing.output = output
        if (existing.kind === "edit") vcsDirtySignal = event.seq
      }
      continue
    }

    if (event.kind === "message.committed" && data.role === "user") {
      const parts = Array.isArray(data.content) ? data.content : []
      const attachments = extractAttachments(parts)
      if (attachments.length > 0) {
        const last = rawItems[rawItems.length - 1]
        if (last && last.kind === "user" && last.attachments.length === 0) {
          last.attachments = attachments
        }
      }
      for (const part of parts) {
        if (typeof part !== "object" || part === null) continue
        const rec = part as Record<string, unknown>
        if (rec.type !== "tool_result") continue
        const callId = String(rec.tool_use_id ?? rec.call_id ?? "")
        const matched = callId ? callById.get(callId) : undefined
        if (!matched) continue
        const text = extractToolResultText(rec.content)
        const isError = rec.is_error === true
        if (text) matched.output = text
        matched.isError = isError
        matched.status = isError ? "error" : "done"
      }
      continue
    }

    if (event.kind === "message.committed" && data.role === "assistant") {
      lastAssistantSeq = event.seq
      const parts = Array.isArray(data.content) ? data.content : []
      const thinkingTexts: string[] = []
      const assistantTexts: string[] = []

      for (const part of parts) {
        if (typeof part !== "object" || part === null) continue
        const rec = part as Record<string, unknown>
        if (rec.type === "thinking" || rec.type === "reasoning") {
          const text = String(rec.thinking ?? rec.text ?? "")
          if (text.trim()) thinkingTexts.push(text)
        } else if (rec.type === "text") {
          const text = String(rec.text ?? "")
          if (text) assistantTexts.push(text)
        } else if (rec.type === "tool_use") {
          const callId = String(rec.id ?? `tu_${event.seq}_${callById.size}`)
          const toolName = String(rec.name ?? "tool")
          const resource = extractResource(toolName, rec.input)
          const toolKind = classifyTool(toolName)
          const existing = callById.get(callId)
          if (existing) {
            if (!existing.resource && resource) existing.resource = resource
            if (existing.input === undefined && rec.input !== undefined) existing.input = rec.input
          } else {
            const entry: ToolCallEntry = {
              id: callId,
              seq: event.seq,
              tool: toolName,
              resource,
              input: rec.input,
              isError: false,
              status: isRunning ? "running" : "done",
              kind: toolKind,
            }
            callById.set(callId, entry)
            rawItems.push({ kind: "tool", call: entry })
          }
          if (toolKind === "edit") recordArtifact(resource, "edited", event.seq)
          else if (toolKind === "read") recordArtifact(resource, "read", event.seq)
        }
      }

      if (thinkingTexts.length > 0) {
        rawItems.push({
          kind: "thinking",
          id: `think_${event.seq}`,
          seq: event.seq,
          text: thinkingTexts.join("\n\n"),
        })
      }
      const joined = assistantTexts.join("")
      if (joined) {
        rawItems.push({
          kind: "assistant",
          id: `asst_${event.seq}`,
          seq: event.seq,
          text: joined,
          recordedAt,
        })
      }
      continue
    }

    if (event.kind === "message.committed" && data.role === "tool") {
      const parts = Array.isArray(data.content) ? data.content : []
      for (const part of parts) {
        if (typeof part !== "object" || part === null) continue
        const rec = part as Record<string, unknown>
        if (rec.type !== "tool_result") continue
        const callId = String(rec.tool_use_id ?? rec.call_id ?? "")
        const text = extractToolResultText(rec.content)
        const isError = rec.is_error === true
        const matched = callId ? callById.get(callId) : undefined
        if (matched) {
          matched.output = text
          matched.isError = isError
          matched.status = isError ? "error" : "done"
        } else if (text) {
          const orphan: ToolCallEntry = {
            id: callId || `tr_${event.seq}`,
            seq: event.seq,
            tool: "tool",
            resource: "",
            output: text,
            isError,
            status: isError ? "error" : "done",
            kind: "other",
          }
          rawItems.push({ kind: "tool", call: orphan })
        }
      }
    }
  }

  // If the run is no longer active, settle any tool call that never received a
  // separate completion frame so spinners never stay stuck after reload.
  if (!isRunning) {
    for (const entry of callById.values()) {
      if (entry.status === "running") entry.status = "done"
    }
  }

  const isRevertedSeq = (seq: number) =>
    revertedRanges.some((range) => seq >= range.fromSeq && seq < range.untilSeq)

  // Collapse adjacent tool entries into clean AGY-style action groups.
  const timeline: TimelineItem[] = []
  for (const item of rawItems) {
    const seq = item.kind === "tool" ? item.call.seq : item.seq
    if (isRevertedSeq(seq)) continue
    if (item.kind === "tool") {
      const prev = timeline[timeline.length - 1]
      if (prev && prev.kind === "toolGroup") {
        prev.calls.push(item.call)
      } else {
        timeline.push({
          kind: "toolGroup",
          id: `tg_${item.call.seq}_${item.call.id}`,
          seq: item.call.seq,
          calls: [item.call],
        })
      }
    } else {
      timeline.push(item)
    }
  }

  const pendingApprovals = Array.from(approvals.values())
  const pendingQuestions = Array.from(questions.values())
  const hasRecentFailure = timeline.some((item) => item.kind === "failure" && item.seq > lastAssistantSeq)
  const status: DerivedSessionView["status"] =
    pendingApprovals.length > 0
      ? "approval"
      : pendingQuestions.length > 0
        ? "question"
        : isRunning
          ? "running"
          : hasRecentFailure
            ? "failed"
            : "idle"

  const activeTools = Array.from(callById.values()).filter((entry) => entry.status === "running")

  return {
    timeline,
    pendingApprovals,
    pendingQuestions,
    activeTools,
    artifacts: Array.from(artifacts.values()).sort((a, b) => b.lastSeq - a.lastSeq),
    running: isRunning,
    status,
    retryNotice: isRunning ? retryNotice : undefined,
    model,
    agent,
    stateRevision,
    vcsDirtySignal,
    usageRevision,
    latestContext,
  }
}

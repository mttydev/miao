export * as ControlProjection from "./projection"

import path from "node:path"

/**
 * The engine stores the model-facing transcript: provider content blocks such
 * as `text`, `reasoning`, `tool_use` and `tool_result`, plus an assistant
 * identity event keyed by the assistant message sequence. The remote protocol
 * publishes the UI-facing `session.next.*` vocabulary instead.
 */

export type Event = {
  readonly type: string
  readonly durable: { readonly seq: number; readonly aggregateID: string; readonly version: 1 }
  readonly data: Record<string, unknown>
  readonly metadata?: unknown
}

export type Message = {
  readonly seq: number
  readonly role: string
  readonly content: unknown
  readonly recorded_at_ms?: number | null
  readonly identity?: Record<string, unknown> | null
}

export type History = {
  readonly data: Event[]
  readonly cursor: number
  readonly hasMore: boolean
}

export type EngineEvent = {
  readonly seq: number
  readonly kind: string
  readonly data: unknown
  readonly recorded_at_ms?: number | null
}

/** One provider step: its assistant id and the identity committed with it. */
export type RunState = {
  assistantID?: string
  profile?: Record<string, unknown>
}

type Block = Record<string, unknown>
type Emit = (type: string, data: Record<string, unknown>, timestamp?: number | null) => void

export function history(
  sessionID: string,
  messages: ReadonlyArray<Message>,
  options: { title?: string; workspace?: string } = {},
): History {
  const events: Event[] = []
  const emit: Emit = (type, data, timestamp) => {
    const value: Record<string, unknown> = { sessionID, ...data }
    if (typeof timestamp === "number") value.timestamp = timestamp
    events.push({ type, durable: { seq: events.length + 1, aggregateID: sessionID, version: 1 }, data: value })
  }
  if (options.title) emit("session.next.info.updated", { title: options.title })

  // Group indices by user turn so we know which assistant message is the final
  // visible reply for a turn and can attach generated/written file paths (`files`)
  // onto its `session.next.step.ended` event.
  const finalAssistantIndexByTurn = computeFinalAssistantIndices(messages)
  const pendingWriteCalls = new Map<string, string[]>()
  const pendingDeleteCalls = new Map<string, string[]>()
  let turnFiles: string[] = []
  let assistantID: string | undefined

  const addTurnFiles = (paths: ReadonlyArray<string>) => {
    for (const candidate of paths) {
      if (turnFiles.length >= 8) break
      if (!turnFiles.some((existing) => sameFilePath(existing, candidate))) {
        turnFiles.push(candidate)
      }
    }
  }
  const removeTurnFiles = (paths: ReadonlyArray<string>) => {
    if (paths.length === 0 || turnFiles.length === 0) return
    turnFiles = turnFiles.filter((existing) => !paths.some((deleted) => sameFilePath(existing, deleted)))
  }

  messages.forEach((message, index) => {
    const timestamp = message.recorded_at_ms
    if (message.role === "assistant") {
      assistantID = messageID(anchorOf(message))
      const profile = message.identity ?? {}
      emit(
        "session.next.step.started",
        { assistantMessageID: assistantID, agent: profile.agent, model: modelOf(profile) },
        timestamp,
      )
      emitParts(emit, assistantID, message.content, timestamp, options.workspace, pendingWriteCalls, pendingDeleteCalls)
      const isFinalInTurn = finalAssistantIndexByTurn.has(index)
      if (isFinalInTurn && options.workspace) {
        const replyText = extractMessagePlainText(message.content)
        addTurnFiles(extractRelativeDeliverablePathsFromText(replyText, options.workspace))
      }
      const endData: Record<string, unknown> = {
        assistantMessageID: assistantID,
        ...stepEnd(profile),
        ...(isFinalInTurn && turnFiles.length > 0 ? { files: [...turnFiles] } : {}),
      }
      emit("session.next.step.ended", endData, timestamp)
      return
    }
    if (message.role !== "user") return
    const blocks = partBlocks(message.content)
    const results = blocks.filter((block) => block.type === "tool_result")
    if (results.length > 0 && results.length === blocks.length) {
      if (assistantID) {
        emitToolResults(
          emit,
          assistantID,
          results,
          timestamp,
          options.workspace,
          pendingWriteCalls,
          pendingDeleteCalls,
          addTurnFiles,
          removeTurnFiles,
        )
      }
      return
    }
    emitPrompt(emit, message.seq, blocks, timestamp)
    assistantID = undefined
    turnFiles = []
    pendingWriteCalls.clear()
    pendingDeleteCalls.clear()
  })
  return { data: events, cursor: events.length, hasMore: false }
}

/**
 * Translate one committed engine event. `state` carries the open provider step
 * across calls; `next` supplies the host's protocol cursor.
 */
export function committed(
  sessionID: string,
  event: EngineEvent,
  state: RunState,
  next: () => number,
): Event[] {
  const events: Event[] = []
  const emit: Emit = (type, data, timestamp) => {
    const value: Record<string, unknown> = { sessionID, ...data }
    if (typeof timestamp === "number") value.timestamp = timestamp
    events.push({ type, durable: { seq: next(), aggregateID: sessionID, version: 1 }, data: value })
  }
  const data = record(event.data) ?? {}
  if (event.kind === "provider.started") {
    const assistantID = messageID(event.seq)
    state.assistantID = assistantID
    const model = modelOf({ provider: data.identity })
    emit("session.next.step.started", { assistantMessageID: assistantID, model }, event.recorded_at_ms)
    return events
  }
  if (event.kind === "assistant.identity") {
    state.profile = data
    return events
  }
  if (event.kind === "message.committed") {
    if (data.role === "assistant") {
      const assistantID = messageID(typeof data.anchor_seq === "number" ? data.anchor_seq : event.seq)
      if (state.assistantID !== assistantID) {
        state.assistantID = assistantID
        emit(
          "session.next.step.started",
          { assistantMessageID: assistantID, agent: state.profile?.agent, model: modelOf(state.profile ?? {}) },
          event.recorded_at_ms,
        )
      }
      emitParts(emit, assistantID, data.content, event.recorded_at_ms)
    }
    if (data.role === "user") {
      const blocks = partBlocks(data.content)
      const results = blocks.filter((block) => block.type === "tool_result")
      if (results.length > 0 && results.length === blocks.length) {
        if (state.assistantID) emitToolResults(emit, state.assistantID, results, event.recorded_at_ms)
      } else {
        emitPrompt(emit, event.seq, blocks, event.recorded_at_ms)
      }
    }
    return events
  }
  if (event.kind === "run.finished") {
    if (state.assistantID) {
      if (data.reason === "failed") {
        emit(
          "session.next.step.failed",
          { assistantMessageID: state.assistantID, error: data.message ?? "failed" },
          event.recorded_at_ms,
        )
      } else
        emit(
          "session.next.step.ended",
          { assistantMessageID: state.assistantID, ...stepEnd(state.profile ?? {}) },
          event.recorded_at_ms,
        )
    }
    state.assistantID = undefined
    state.profile = undefined
  }
  return events
}

function emitParts(
  emit: Emit,
  assistantID: string,
  content: unknown,
  timestamp?: number | null,
  workspace?: string,
  pendingWriteCalls?: Map<string, string[]>,
  pendingDeleteCalls?: Map<string, string[]>,
) {
  partBlocks(content).forEach((block, index) => {
    if (block.type === "text") {
      const textID = partID(assistantID, "text", index)
      emit("session.next.text.started", { assistantMessageID: assistantID, textID }, timestamp)
      emit("session.next.text.ended", { assistantMessageID: assistantID, textID, text: block.text ?? "" }, timestamp)
    }
    if (block.type === "reasoning") {
      const reasoningID = partID(assistantID, "reasoning", index)
      emit("session.next.reasoning.started", { assistantMessageID: assistantID, reasoningID }, timestamp)
      emit(
        "session.next.reasoning.ended",
        {
          assistantMessageID: assistantID,
          reasoningID,
          text: block.text ?? "",
          ...(block.providerMetadata === undefined ? {} : { providerMetadata: block.providerMetadata }),
        },
        timestamp,
      )
    }
    if (block.type === "tool_use") {
      const callID = String(block.id ?? "")
      if (!callID) return
      const toolName = String(block.name ?? "")
      const input = record(block.input) ?? {}
      if (pendingWriteCalls) {
        const written = extractWrittenPathsFromTool(toolName, input, workspace)
        if (written.length > 0) pendingWriteCalls.set(callID, written)
      }
      if (pendingDeleteCalls) {
        const deleted = extractDeletedPathsFromTool(toolName, input, workspace)
        if (deleted.length > 0) pendingDeleteCalls.set(callID, deleted)
      }
      emit("session.next.tool.input.started", { assistantMessageID: assistantID, callID, name: toolName }, timestamp)
      emit("session.next.tool.input.ended", { assistantMessageID: assistantID, callID, text: JSON.stringify(input) }, timestamp)
      emit("session.next.tool.called", { assistantMessageID: assistantID, callID, input, provider: { executed: true } }, timestamp)
    }
  })
}

function emitPrompt(emit: Emit, seq: number, blocks: Block[], timestamp?: number | null) {
  const text = blocks
    .filter((block) => block.type === "text")
    .map((block) => String(block.text ?? ""))
    .join("\n")
  emit(
    "session.next.prompted",
    {
      messageID: messageID(seq),
      prompt: {
        text,
        content: blocks
          .filter((block) => block.type === "text")
          .map((block) => ({ type: "text", text: block.text ?? "" })),
      },
    },
    timestamp,
  )
}

function emitToolResults(
  emit: Emit,
  assistantID: string,
  results: Block[],
  timestamp?: number | null,
  workspace?: string,
  pendingWriteCalls?: Map<string, string[]>,
  pendingDeleteCalls?: Map<string, string[]>,
  onWrittenPaths?: (paths: ReadonlyArray<string>) => void,
  onDeletedPaths?: (paths: ReadonlyArray<string>) => void,
) {
  for (const result of results) {
    const callID = String(result.tool_use_id ?? "")
    if (!callID) continue
    const text = typeof result.content === "string" ? result.content : JSON.stringify(result.content ?? "")
    const parsed = parse(text)
    const failed = result.is_error === true
    let outputPaths: string[] = []
    if (!failed) {
      const fromInput = pendingWriteCalls?.get(callID) ?? []
      const fromResult = extractPathsFromToolResult(parsed, workspace)
      for (const candidate of [...fromInput, ...fromResult]) {
        if (!outputPaths.some((existing) => sameFilePath(existing, candidate))) {
          outputPaths.push(candidate)
        }
      }
      if (outputPaths.length > 0) onWrittenPaths?.(outputPaths)
      const deleted = pendingDeleteCalls?.get(callID) ?? []
      if (deleted.length > 0) onDeletedPaths?.(deleted)
    }
    pendingWriteCalls?.delete(callID)
    pendingDeleteCalls?.delete(callID)
    emit(
      failed ? "session.next.tool.failed" : "session.next.tool.success",
      {
        assistantMessageID: assistantID,
        callID,
        content: [{ type: "text", text }],
        structured: parsed ?? {},
        result: parsed,
        ...(!failed && outputPaths.length > 0 ? { outputPaths } : {}),
        ...(failed ? { error: text } : {}),
      },
      timestamp,
    )
  }
}

const DELIVERABLE_EXTENSIONS = new Set([
  "md",
  "markdown",
  "txt",
  "pdf",
  "doc",
  "docx",
  "ppt",
  "pptx",
  "xls",
  "xlsx",
  "csv",
  "png",
  "jpg",
  "jpeg",
  "webp",
  "gif",
  "svg",
  "zip",
  "tar",
  "gz",
  "tgz",
  "html",
  "json",
  "mp3",
  "wav",
  "mp4",
  "mov",
])

const WINDOWS_DRIVE_RE = /^[A-Za-z]:[/\\]/

function isAbsoluteFilePath(raw: string): boolean {
  return raw.startsWith("/") || raw.startsWith("~/") || WINDOWS_DRIVE_RE.test(raw)
}

function sameFilePath(a: string, b: string): boolean {
  if (a === b) return true
  if (WINDOWS_DRIVE_RE.test(a) && WINDOWS_DRIVE_RE.test(b)) {
    return a.replace(/\\/g, "/").toLowerCase() === b.replace(/\\/g, "/").toLowerCase()
  }
  return false
}

function resolveWorkspacePath(raw: string, workspace?: string): string | undefined {
  let cleaned = raw.trim().replace(/^[`"'(\[<]+|[`"')\]>,，。；;]+$/g, "").trim()
  if (!cleaned || /[\r\n\0]/.test(cleaned) || /^(?:https?|mailto|data):/i.test(cleaned)) {
    return undefined
  }
  if (/^file:\/\//i.test(cleaned)) {
    cleaned = cleaned.replace(/^file:\/\//i, "")
    try {
      cleaned = decodeURIComponent(cleaned)
    } catch {
      // keep raw path if percent-decoding fails
    }
    if (/^\/[A-Za-z]:\//.test(cleaned)) cleaned = cleaned.slice(1)
  }
  cleaned = cleaned.replace(/#L\d+(?:-L?\d+)?$/i, "")
  if (!cleaned) return undefined
  if (isAbsoluteFilePath(cleaned)) return cleaned
  const base = workspace?.trim()
  if (!base || !isAbsoluteFilePath(base)) return undefined
  if (WINDOWS_DRIVE_RE.test(base)) {
    return path.win32.resolve(base, cleaned)
  }
  return path.posix.resolve(base, cleaned)
}

function extractWrittenPathsFromTool(toolName: string, input: Record<string, unknown>, workspace?: string): string[] {
  const lower = toolName.trim().toLowerCase()
  if (!lower) return []
  if (/^(?:read|view|cat|stat|grep|search|find|glob|list|ls|delete|remove|rm)\b/.test(lower)) return []
  if (!/(?:write|create|save|export|generate|patch|edit)/.test(lower)) return []
  const candidates: string[] = []
  for (const key of ["path", "file_path", "filePath", "output_path", "outputPath", "target", "destination", "filename"]) {
    const val = input[key]
    if (typeof val === "string" && val.trim()) candidates.push(val.trim())
  }
  for (const key of ["paths", "output_paths", "outputPaths"]) {
    const val = input[key]
    if (Array.isArray(val)) {
      for (const item of val) {
        if (typeof item === "string" && item.trim()) candidates.push(item.trim())
      }
    }
  }
  for (const key of ["patch", "input", "diff"]) {
    const val = input[key]
    if (typeof val !== "string" || !val.includes("*** ")) continue
    for (const line of val.split(/\r?\n/)) {
      const m = /^\*\*\*\s+(?:Add|Update)\s+File:\s+(.+?)\s*$/.exec(line)
      if (m?.[1]) candidates.push(m[1])
    }
  }
  const resolved: string[] = []
  for (const raw of candidates) {
    const full = resolveWorkspacePath(raw, workspace)
    if (full && !resolved.some((existing) => sameFilePath(existing, full))) {
      resolved.push(full)
    }
  }
  return resolved
}

function extractDeletedPathsFromTool(toolName: string, input: Record<string, unknown>, workspace?: string): string[] {
  const lower = toolName.trim().toLowerCase()
  if (!/(?:delete|remove)/.test(lower)) return []
  const resolved: string[] = []
  for (const key of ["path", "file_path", "filePath", "target"]) {
    const val = input[key]
    if (typeof val === "string" && val.trim()) {
      const full = resolveWorkspacePath(val, workspace)
      if (full) resolved.push(full)
    }
  }
  return resolved
}

function extractPathsFromToolResult(parsed: unknown, workspace?: string): string[] {
  const obj = record(parsed)
  if (!obj) return []
  const rawList: string[] = []
  for (const key of ["outputPaths", "output_paths"]) {
    const val = obj[key]
    if (Array.isArray(val)) {
      for (const item of val) {
        if (typeof item === "string" && item.trim()) rawList.push(item.trim())
      }
    }
  }
  for (const key of ["outputPath", "output_path"]) {
    const val = obj[key]
    if (typeof val === "string" && val.trim()) rawList.push(val.trim())
  }
  const resolved: string[] = []
  for (const raw of rawList) {
    const full = resolveWorkspacePath(raw, workspace)
    if (full && !resolved.some((existing) => sameFilePath(existing, full))) {
      resolved.push(full)
    }
  }
  return resolved
}

function extractMessagePlainText(content: unknown): string {
  return partBlocks(content)
    .filter((block) => block.type === "text" && typeof block.text === "string")
    .map((block) => String(block.text))
    .join("\n")
}

function extractRelativeDeliverablePathsFromText(text: string, workspace?: string): string[] {
  if (!text || !workspace || !isAbsoluteFilePath(workspace)) return []
  const resolved: string[] = []
  const backtickRe = /`([^`\r\n]{3,200})`/g
  for (const match of text.matchAll(backtickRe)) {
    const raw = match[1]?.trim()
    if (!raw || isAbsoluteFilePath(raw) || raw.includes("://") || /\s{2,}/.test(raw)) continue
    const ext = raw.split(".").pop()?.toLowerCase() ?? ""
    if (!DELIVERABLE_EXTENSIONS.has(ext)) continue
    const full = resolveWorkspacePath(raw, workspace)
    if (full && !resolved.some((existing) => sameFilePath(existing, full))) {
      resolved.push(full)
    }
  }
  return resolved
}

function computeFinalAssistantIndices(messages: ReadonlyArray<Message>): Set<number> {
  const result = new Set<number>()
  let lastAssistantWithText = -1
  let lastAssistantAny = -1
  const flush = () => {
    if (lastAssistantWithText >= 0) result.add(lastAssistantWithText)
    else if (lastAssistantAny >= 0) result.add(lastAssistantAny)
    lastAssistantWithText = -1
    lastAssistantAny = -1
  }
  messages.forEach((message, index) => {
    if (message.role === "assistant") {
      lastAssistantAny = index
      if (extractMessagePlainText(message.content).trim().length > 0) {
        lastAssistantWithText = index
      }
      return
    }
    if (message.role === "user") {
      const blocks = partBlocks(message.content)
      const results = blocks.filter((block) => block.type === "tool_result")
      if (results.length > 0 && results.length === blocks.length) return
      flush()
    }
  })
  flush()
  return result
}

function stepEnd(profile: Record<string, unknown>) {
  const tokens = profile.tokens ?? profile.usage
  return {
    finish: profile.finish ?? "stop",
    ...(tokens === undefined ? {} : { tokens }),
    ...(profile.cost === undefined ? {} : { cost: profile.cost }),
    ...(profile.ttft === undefined ? {} : { ttft: profile.ttft }),
  }
}

function modelOf(profile: Record<string, unknown>) {
  return record(profile.provider)?.model ?? profile.model
}

function anchorOf(message: Message) {
  const anchor = message.identity?.anchor_seq
  return typeof anchor === "number" ? anchor : message.seq
}

function partBlocks(value: unknown): Block[] {
  return Array.isArray(value) ? value.filter((entry): entry is Block => record(entry) !== undefined) : []
}

function record(value: unknown): Block | undefined {
  return typeof value === "object" && value !== null && !Array.isArray(value) ? (value as Block) : undefined
}

function parse(value: string): unknown {
  try {
    return JSON.parse(value)
  } catch {
    return undefined
  }
}

function messageID(seq: number) {
  return `msg_${seq}`
}

function partID(assistantID: string, kind: string, index: number) {
  return `${kind}_${assistantID}_${index}`
}

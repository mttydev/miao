import type { EngineEvent } from "@miao/app"

export type MentionKind = "file" | "changes" | "artifacts" | "session"

export type ContextMention = {
  id: string
  kind: MentionKind
  label: string
  path?: string
  sessionId?: string
  isExternal?: boolean
  detail?: string
}

export type SessionMentionSource = {
  id: string
  title: string
  detail?: string
  isExternal?: boolean
}

export type MentionTrigger = {
  start: number
  end: number
  query: string
}

/**
 * Detects an active `@query` mention token ending at `cursor`.
 * Ignores email-like tokens where `@` is preceded by a non-whitespace character.
 */
export function extractActiveMentionQuery(text: string, cursor: number): MentionTrigger | undefined {
  const clamped = Math.max(0, Math.min(cursor, text.length))
  const before = text.slice(0, clamped)
  const atIndex = before.lastIndexOf("@")
  if (atIndex < 0) return undefined
  if (atIndex > 0 && !/\s/.test(before[atIndex - 1])) return undefined
  const query = before.slice(atIndex + 1)
  if (/[\s\r\n]/.test(query)) return undefined
  return { start: atIndex, end: clamped, query }
}

/**
 * Parses `git ls-files` or file listing stdout into normalized unique relative paths.
 */
export function parseWorkspaceFileList(output: string, maxFiles = 3000): string[] {
  const seen = new Set<string>()
  const out: string[] = []
  for (const raw of output.split(/\r?\n/)) {
    const cleaned = raw.trim().replace(/\\/g, "/").replace(/^\.\//, "")
    if (!cleaned || seen.has(cleaned)) continue
    seen.add(cleaned)
    out.push(cleaned)
    if (out.length >= maxFiles) break
  }
  return out
}

function fuzzyScore(needle: string, haystack: string): number {
  if (!needle) return 1
  const lowerNeedle = needle.toLowerCase()
  const lowerHay = haystack.toLowerCase()
  const slashIdx = lowerHay.lastIndexOf("/")
  const base = slashIdx >= 0 ? lowerHay.slice(slashIdx + 1) : lowerHay

  if (base === lowerNeedle) return 120
  if (base.startsWith(lowerNeedle)) return 100 - Math.min(20, base.length - lowerNeedle.length)
  if (lowerHay === lowerNeedle) return 95
  if (base.includes(lowerNeedle)) return 80
  if (lowerHay.includes(lowerNeedle)) return 65

  let pos = 0
  let streak = 0
  let bonus = 0
  for (let i = 0; i < lowerHay.length && pos < lowerNeedle.length; i += 1) {
    if (lowerHay[i] === lowerNeedle[pos]) {
      pos += 1
      streak += 1
      bonus += streak > 1 ? 3 : 1
      continue
    }
    streak = 0
  }
  if (pos < lowerNeedle.length) return 0
  return Math.max(10, Math.min(55, 20 + bonus))
}

export function rankMentionCandidates(
  query: string,
  input: {
    changedFiles: string[]
    artifactFiles: string[]
    workspaceFiles: string[]
    sessions?: SessionMentionSource[]
    selectedIds?: ReadonlySet<string>
  },
  limit = 10,
): ContextMention[] {
  const trimmed = query.trim()
  const selected = input.selectedIds ?? new Set<string>()
  const scored: Array<{ item: ContextMention; score: number }> = []

  if (input.changedFiles.length > 0 && !selected.has("changes")) {
    const score = trimmed ? fuzzyScore(trimmed, "changes git diff") : 150
    if (score > 0) {
      scored.push({
        item: {
          id: "changes",
          kind: "changes",
          label: "@changes",
          detail: `${input.changedFiles.length}`,
        },
        score: score + 30,
      })
    }
  }

  if (input.artifactFiles.length > 0 && !selected.has("artifacts")) {
    const score = trimmed ? fuzzyScore(trimmed, "artifacts touched files") : 140
    if (score > 0) {
      scored.push({
        item: {
          id: "artifacts",
          kind: "artifacts",
          label: "@artifacts",
          detail: `${input.artifactFiles.length}`,
        },
        score: score + 25,
      })
    }
  }

  const changedSet = new Set(input.changedFiles)
  const artifactSet = new Set(input.artifactFiles)
  const seen = new Set<string>()
  const orderedPaths = [...input.changedFiles, ...input.artifactFiles, ...input.workspaceFiles]

  for (const rawPath of orderedPaths) {
    const path = rawPath.replace(/\\/g, "/").replace(/^\.\//, "")
    if (!path || seen.has(path)) continue
    seen.add(path)
    const id = `file:${path}`
    if (selected.has(id)) continue

    const baseScore = fuzzyScore(trimmed, path)
    if (baseScore <= 0) continue

    const boost = changedSet.has(path) ? 20 : artifactSet.has(path) ? 12 : 0
    const parts = path.split("/")
    const label = parts[parts.length - 1] || path
    const detail = parts.length > 1 ? parts.slice(0, -1).join("/") : undefined
    scored.push({
      item: { id, kind: "file", label, path, detail },
      score: baseScore + boost,
    })
  }

  const sessionQuery = trimmed.toLowerCase().startsWith("session:")
    ? trimmed.slice("session:".length).trim()
    : trimmed.toLowerCase() === "session" || trimmed === "会话"
      ? ""
      : trimmed
  const explicitSessionQuery =
    trimmed.toLowerCase().startsWith("session") || trimmed.startsWith("会话")
  const sessionList = input.sessions ?? []
  for (let i = 0; i < sessionList.length; i += 1) {
    const sess = sessionList[i]
    if (!sess.id || !sess.title.trim()) continue
    const id = `session:${sess.id}`
    if (selected.has(id)) continue
    const hay = `${sess.title} ${sess.detail ?? ""} ${sess.isExternal ? "external 外部同步" : "session 会话"}`
    const baseScore = sessionQuery ? fuzzyScore(sessionQuery, hay) : explicitSessionQuery ? 125 : 42
    if (baseScore <= 0) continue
    const recencyBoost = Math.max(0, 10 - i)
    const explicitBoost = explicitSessionQuery ? 35 : 0
    scored.push({
      item: {
        id,
        kind: "session",
        label: sess.title.trim(),
        sessionId: sess.id,
        isExternal: sess.isExternal,
        detail: sess.detail,
      },
      score: baseScore + recencyBoost + explicitBoost,
    })
  }

  return scored
    .sort((a, b) => b.score - a.score || (a.item.path ?? a.item.label).localeCompare(b.item.path ?? b.item.label))
    .slice(0, limit)
    .map((entry) => entry.item)
}

function extractEventText(content: unknown): string {
  if (typeof content === "string") return content.trim()
  if (!Array.isArray(content)) return ""
  const parts: string[] = []
  for (const block of content) {
    if (!block || typeof block !== "object") continue
    const rec = block as Record<string, unknown>
    if (rec.type === "text" && typeof rec.text === "string" && rec.text.trim()) {
      parts.push(rec.text.trim())
    }
  }
  return parts.join("\n").trim()
}

function truncateBounded(text: string, limit: number): string {
  const clean = text.trim()
  if (clean.length <= limit) return clean
  return `${clean.slice(0, Math.max(0, limit - 1)).trimEnd()}…`
}

/**
 * Builds a bounded, read-only snapshot from any past Session's durable events
 * (including externally synced `ext_*` sessions) so referencing a long history
 * via `@session` never overflows the active context window.
 */
export function buildSessionReferenceSnapshot(
  events: ReadonlyArray<EngineEvent>,
  options: { sessionId: string; title?: string; maxChars?: number },
): string {
  const maxChars = options.maxChars ?? 3600
  const sorted = [...events].sort((a, b) => a.seq - b.seq)
  const turns: Array<{ role: "user" | "assistant"; text: string }> = []
  const touchedFiles = new Set<string>()

  for (const ev of sorted) {
    const data = (ev.data ?? {}) as Record<string, unknown>
    if (ev.kind === "input.promoted" && typeof data.prompt === "string" && data.prompt.trim()) {
      turns.push({ role: "user", text: data.prompt.trim() })
      continue
    }
    if (ev.kind === "message.committed") {
      const role = data.role === "user" ? "user" : data.role === "assistant" ? "assistant" : undefined
      if (!role) continue
      const text = extractEventText(data.content)
      if (text) turns.push({ role, text })
      continue
    }
    if (ev.kind === "tool.started" && typeof data.resource === "string" && data.resource.trim()) {
      const res = data.resource.trim()
      if (res.includes("/") || res.includes("\\") || /\.[a-z0-9]{1,8}$/i.test(res)) {
        touchedFiles.add(res)
      }
    }
  }

  const recentTurns = turns.slice(-6)
  const headerLines = [
    `Title: ${(options.title || options.sessionId).trim()}`,
    `Session ID: ${options.sessionId}`,
  ]
  if (options.sessionId.startsWith("ext_")) {
    headerLines.push("Origin: Externally synced history (read-only snapshot)")
  }
  if (touchedFiles.size > 0) {
    headerLines.push(`Touched files: ${Array.from(touchedFiles).slice(0, 12).join(", ")}`)
  }
  const bodyLines = recentTurns.map((turn) => {
    const tag = turn.role === "user" ? "User" : "Assistant"
    return `${tag}: ${truncateBounded(turn.text, 520)}`
  })
  if (bodyLines.length === 0) {
    bodyLines.push("(No committed transcript messages found in this session.)")
  }
  const combined = [...headerLines, "", ...bodyLines].join("\n")
  return truncateBounded(combined, maxChars)
}

/**
 * Removes the active `@query` token once the user picks a mention chip.
 */
export function removeMentionTrigger(
  text: string,
  trigger: MentionTrigger,
): { text: string; cursor: number } {
  const before = text.slice(0, trigger.start)
  const after = text.slice(trigger.end)
  const collapsed =
    before.endsWith(" ") && after.startsWith(" ")
      ? `${before}${after.slice(1)}`
      : `${before}${after}`
  return { text: collapsed, cursor: trigger.start }
}

/**
 * Formats attached context mentions into a clean, engine-readable header
 * ahead of the user's prompt so CLI, Desktop, and Mobile transcripts stay consistent.
 */
export function composePromptWithMentions(
  prompt: string,
  mentions: ContextMention[],
  options?: {
    changedFiles?: string[]
    artifactFiles?: string[]
    sessionSnapshots?: Record<string, string>
  },
): string {
  const trimmed = prompt.trim()
  if (mentions.length === 0) return trimmed

  const lines: string[] = []
  const sessionBlocks: string[] = []
  for (const mention of mentions) {
    if (mention.kind === "file" && mention.path) {
      lines.push(`- @${mention.path}`)
      continue
    }
    if (mention.kind === "changes") {
      const changed = (options?.changedFiles ?? []).slice(0, 30)
      lines.push(
        changed.length > 0
          ? `- @changes (uncommitted git files: ${changed.map((p) => `@${p}`).join(", ")})`
          : "- @changes (current uncommitted git changes)",
      )
      continue
    }
    if (mention.kind === "artifacts") {
      const touched = (options?.artifactFiles ?? []).slice(0, 30)
      lines.push(
        touched.length > 0
          ? `- @artifacts (recently touched files: ${touched.map((p) => `@${p}`).join(", ")})`
          : "- @artifacts (recently touched session files)",
      )
      continue
    }
    if (mention.kind === "session" && mention.sessionId) {
      lines.push(`- @session:${mention.sessionId} (${mention.label})`)
      const snap = options?.sessionSnapshots?.[mention.sessionId]?.trim()
      if (snap) {
        sessionBlocks.push(
          `<referenced_session id="${mention.sessionId}" title="${mention.label.replaceAll('"', "'")}">\n${snap}\n</referenced_session>`,
        )
      }
    }
  }

  const parts = [`Referenced context:\n${lines.join("\n")}`]
  if (sessionBlocks.length > 0) parts.push(sessionBlocks.join("\n\n"))
  if (trimmed) parts.push(trimmed)
  return parts.join("\n\n")
}

export type MentionKind = "file" | "changes" | "artifacts"

export type ContextMention = {
  id: string
  kind: MentionKind
  label: string
  path?: string
  detail?: string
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

  return scored
    .sort((a, b) => b.score - a.score || (a.item.path ?? a.item.label).localeCompare(b.item.path ?? b.item.label))
    .slice(0, limit)
    .map((entry) => entry.item)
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
  options?: { changedFiles?: string[]; artifactFiles?: string[] },
): string {
  const trimmed = prompt.trim()
  if (mentions.length === 0) return trimmed

  const lines: string[] = []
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
    }
  }

  const header = `Referenced context:\n${lines.join("\n")}`
  if (!trimmed) return header
  return `${header}\n\n${trimmed}`
}

import type { EngineSessionSummary } from "@miao/app"

const PLACEHOLDER_TITLES = new Set(["新的任务", "new task", "untitled"])

export function isPlaceholderSessionTitle(title: string | undefined): boolean {
  const trimmed = title?.trim() ?? ""
  return trimmed.length === 0 || PLACEHOLDER_TITLES.has(trimmed.toLowerCase())
}

export function initialSessionTitle(prompt: string | undefined): string {
  const firstLine = (prompt ?? "")
    .split(/\r?\n/)
    .map((line) => line.replace(/\s+/g, " ").trim())
    .find((line) => line.length > 0)
  if (!firstLine) return ""
  return firstLine.length > 48 ? `${firstLine.slice(0, 48).trimEnd()}…` : firstLine
}

export function resolveSessionDisplayTitle(
  title: string | undefined,
  preview: string | undefined,
  fallback: string,
): string {
  const trimmedTitle = title?.trim() ?? ""
  if (trimmedTitle && !isPlaceholderSessionTitle(trimmedTitle)) return trimmedTitle
  const snippet = (preview ?? "").replace(/\s+/g, " ").trim()
  if (snippet) return snippet
  return fallback
}

/**
 * A persisted catalog row that was initialized without any user prompt or reply
 * should not pollute the sidebar (matching iOS `#3637`). Explicitly renamed,
 * pinned, archived, active, or currently-selected sessions remain visible.
 */
export function isEmptyDraftSession(session: EngineSessionSummary, selectedId?: string): boolean {
  if (selectedId && session.id === selectedId) return false
  if (session.pinned || session.archived || session.activeRun) return false
  if (session.preview?.trim()) return false
  return isPlaceholderSessionTitle(session.title)
}

export function isSessionToday(updatedAt: number, now = Date.now()): boolean {
  if (!Number.isFinite(updatedAt) || updatedAt <= 0) return false
  return new Date(updatedAt).toDateString() === new Date(now).toDateString()
}

export function formatSessionTimestamp(
  updatedAt: number,
  justNow: string,
  isZh: boolean,
  now = Date.now(),
): string {
  if (!Number.isFinite(updatedAt) || updatedAt <= 0) return ""
  const delta = now - updatedAt
  if (delta >= 0 && delta < 60_000) return justNow
  const date = new Date(updatedAt)
  const current = new Date(now)
  if (date.toDateString() === current.toDateString()) {
    return date.toLocaleTimeString(isZh ? "zh-CN" : "en-US", {
      hour: "2-digit",
      minute: "2-digit",
      hour12: false,
    })
  }
  if (date.getFullYear() === current.getFullYear()) {
    return date.toLocaleDateString(isZh ? "zh-CN" : "en-US", { month: "short", day: "numeric" })
  }
  return date.toLocaleDateString(isZh ? "zh-CN" : "en-US", {
    year: "numeric",
    month: "short",
    day: "numeric",
  })
}

export function matchSessionToResume(
  sessions: readonly EngineSessionSummary[],
  rawQuery: string,
  fallbackTitle: string,
): EngineSessionSummary | undefined {
  const query = rawQuery.trim()
  if (!query) return undefined
  const exactId = sessions.find((item) => item.id === query)
  if (exactId) return exactId
  const prefixMatches = sessions.filter((item) => item.id.startsWith(query))
  if (prefixMatches.length === 1) return prefixMatches[0]
  const lower = query.toLowerCase()
  const exactTitleMatches = sessions.filter(
    (item) => resolveSessionDisplayTitle(item.title, item.preview, fallbackTitle).toLowerCase() === lower,
  )
  if (exactTitleMatches.length === 1) return exactTitleMatches[0]
  const partialMatches = sessions.filter((item) => {
    const title = resolveSessionDisplayTitle(item.title, item.preview, fallbackTitle).toLowerCase()
    const preview = (item.preview ?? "").toLowerCase()
    return item.id.toLowerCase().includes(lower) || title.includes(lower) || preview.includes(lower)
  })
  if (partialMatches.length === 1) return partialMatches[0]
  return undefined
}

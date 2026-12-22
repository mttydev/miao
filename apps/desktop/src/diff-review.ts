import type { EngineVcsFile } from "@miao/app"

export type DiffLineKind = "added" | "removed" | "context" | "hunk" | "header"

export type ParsedDiffLine = {
  index: number
  raw: string
  kind: DiffLineKind
  oldLine?: number
  newLine?: number
  commentable: boolean
}

export type DiffReviewComment = {
  id: string
  path: string
  line: number
  side: "new" | "old"
  snippet: string
  comment: string
}

export type DiffScope = "all" | "latest"

const HUNK_HEADER_RE = /^@@ -(\d+)(?:,\d+)? \+(\d+)(?:,\d+)? @@/

/**
 * Parses a unified diff string into line-numbered entries so inline review
 * comments can anchor precisely to `path:line`.
 */
export function parseUnifiedDiffLines(diff: string): ParsedDiffLine[] {
  const rawLines = diff.split("\n")
  const out: ParsedDiffLine[] = []
  let oldCursor: number | undefined
  let newCursor: number | undefined

  for (let i = 0; i < rawLines.length; i += 1) {
    const raw = rawLines[i]
    const hunkMatch = HUNK_HEADER_RE.exec(raw)
    if (hunkMatch) {
      oldCursor = Number(hunkMatch[1])
      newCursor = Number(hunkMatch[2])
      out.push({ index: i, raw, kind: "hunk", commentable: false })
      continue
    }
    if (
      raw.startsWith("diff ") ||
      raw.startsWith("index ") ||
      raw.startsWith("--- ") ||
      raw.startsWith("+++ ") ||
      raw.startsWith("\\ No newline")
    ) {
      out.push({ index: i, raw, kind: "header", commentable: false })
      continue
    }
    if (raw.startsWith("+") && !raw.startsWith("+++")) {
      const currentNew = newCursor
      if (newCursor !== undefined) newCursor += 1
      out.push({
        index: i,
        raw,
        kind: "added",
        newLine: currentNew,
        commentable: currentNew !== undefined,
      })
      continue
    }
    if (raw.startsWith("-") && !raw.startsWith("---")) {
      const currentOld = oldCursor
      if (oldCursor !== undefined) oldCursor += 1
      out.push({
        index: i,
        raw,
        kind: "removed",
        oldLine: currentOld,
        commentable: currentOld !== undefined,
      })
      continue
    }
    const currentOld = oldCursor
    const currentNew = newCursor
    if (oldCursor !== undefined) oldCursor += 1
    if (newCursor !== undefined) newCursor += 1
    out.push({
      index: i,
      raw,
      kind: "context",
      oldLine: currentOld,
      newLine: currentNew,
      commentable: currentNew !== undefined || currentOld !== undefined,
    })
  }
  return out
}

/**
 * Formats queued inline diff review comments into a crisp prompt with exact
 * `path:line` anchors so miao can apply targeted fixes immediately.
 */
export function formatDiffReviewPrompt(comments: DiffReviewComment[]): string {
  if (comments.length === 0) return ""
  const header =
    comments.length === 1
      ? "Please address this code review comment:"
      : `Please address these ${comments.length} code review comments:`
  const items = comments.map((item, idx) => {
    const sideLabel = item.side === "old" ? " (removed line)" : ""
    const cleanSnippet = item.snippet.replace(/^[+-]/, "").trim()
    const codeHint = cleanSnippet ? `\n   \`${cleanSnippet.slice(0, 120)}\`` : ""
    return `${idx + 1}. \`${item.path}:${item.line}\`${sideLabel}:${codeHint}\n   ${item.comment.trim()}`
  })
  return `${header}\n\n${items.join("\n\n")}`
}

function sanitizeShellArg(value: string): string | undefined {
  const cleaned = value.trim()
  if (!cleaned || /[\r\n\0`$"\\]/.test(cleaned)) return undefined
  return cleaned
}

/**
 * Builds a safe single-file discard command (checkout for tracked, clean for untracked).
 */
export function buildDiscardFileCommand(path: string, untracked: boolean): string | undefined {
  const safe = sanitizeShellArg(path)
  if (!safe) return undefined
  return untracked ? `git clean -f -- "${safe}"` : `git checkout -- "${safe}"`
}

/**
 * Builds a cross-platform command to open the current workspace/worktree in `mtty`
 * via its MTP control plane (`mtty-cli pane new --cwd ...`), falling back to launching `mtty`.
 */
export function buildOpenInMttyCommand(workspace?: string): string {
  const safe = workspace ? workspace.trim().replace(/[\r\n\0`"$]/g, "") : ""
  if (!safe) return "mtty-cli pane new || mtty"
  return `mtty-cli pane new --cwd "${safe}" || mtty`
}

/**
 * Builds a command to open a specific file inside `mtty`'s built-in editor.
 */
export function buildEditInMttyCommand(filePath: string): string | undefined {
  const safe = filePath.trim().replace(/[\r\n\0`"$]/g, "")
  if (!safe) return undefined
  return `mtty-cli edit "${safe}"`
}

function normalizeRelPath(path: string): string {
  return path.trim().replace(/\\/g, "/").replace(/^\.\//, "")
}

/**
 * Filters Git changed files by diff scope (`all` uncommitted vs `latest` turn edits).
 */
export function filterFilesByScope(
  files: EngineVcsFile[],
  scope: DiffScope,
  latestTurnPaths: ReadonlySet<string>,
): EngineVcsFile[] {
  if (scope === "all" || latestTurnPaths.size === 0) return files
  const normalizedLatest = new Set(Array.from(latestTurnPaths).map(normalizeRelPath))
  return files.filter((file) => {
    const rel = normalizeRelPath(file.path)
    if (normalizedLatest.has(rel)) return true
    for (const candidate of normalizedLatest) {
      if (candidate.endsWith(`/${rel}`) || rel.endsWith(`/${candidate}`)) return true
    }
    return false
  })
}

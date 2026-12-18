/**
 * Pure helpers for T3-style Git workflow actions (Commit, Push, PR creation)
 * and isolated Git worktree naming.
 */

export function normalizeWorktreeName(raw: string): string {
  return raw
    .trim()
    .toLowerCase()
    .replace(/[^a-z0-9._-]+/g, "-")
    .replace(/^[._-]+|[._-]+$/g, "")
    .slice(0, 48)
}

/**
 * Build a cross-shell (`cmd /c` on Windows, `sh -c` on Unix) commit command.
 * Strips control chars and escapes double quotes / backticks / dollar signs so
 * arbitrary user commit messages never execute shell subexpressions.
 */
export function buildGitCommitCommand(message: string): string | undefined {
  const cleaned = message
    .replace(/[\r\n]+/g, " ")
    .replace(/\s+/g, " ")
    .trim()
  if (!cleaned) return undefined
  const escaped = cleaned
    .replace(/\\/g, "\\\\")
    .replace(/"/g, '\\"')
    .replace(/`/g, "'")
    .replace(/\$/g, "")
    .replace(/%/g, "pct")
  return `git add -A && git commit -m "${escaped}"`
}

export function extractPrUrl(output: string): string | undefined {
  const match = output.match(/https?:\/\/[^\s"'<>]+\/(?:pull|merge_requests)\/\d+/i)
  return match?.[0]
}

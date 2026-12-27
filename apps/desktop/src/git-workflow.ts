/**
 * Pure helpers for Git workflow actions (Commit, Push, PR creation, PR checks/review triage)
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

export type PrCheckFailure = {
  name: string
  conclusion: string
  url?: string
}

export type PrReviewNote = {
  author: string
  state?: string
  body: string
}

export type PrFeedback = {
  number: number
  title: string
  url?: string
  branch?: string
  failedChecks: PrCheckFailure[]
  pendingChecks: number
  reviewNotes: PrReviewNote[]
}

const FAILING_CONCLUSIONS = new Set([
  "FAILURE",
  "TIMED_OUT",
  "CANCELLED",
  "ACTION_REQUIRED",
  "STARTUP_FAILURE",
  "ERROR",
])

const PENDING_STATES = new Set(["IN_PROGRESS", "QUEUED", "PENDING", "EXPECTED", "WAITING", "REQUESTED"])

export function buildFetchPrFeedbackCommand(): string {
  return "gh pr view --json number,title,url,headRefName,statusCheckRollup,reviews,comments"
}

export function parsePrFeedback(output: string): PrFeedback | undefined {
  const start = output.indexOf("{")
  const end = output.lastIndexOf("}")
  if (start < 0 || end <= start) return undefined
  let parsed: Record<string, unknown>
  try {
    parsed = JSON.parse(output.slice(start, end + 1)) as Record<string, unknown>
  } catch {
    return undefined
  }
  const number = typeof parsed.number === "number" ? parsed.number : undefined
  if (!number) return undefined
  const title = typeof parsed.title === "string" ? parsed.title.trim() : `PR #${number}`
  const url = typeof parsed.url === "string" && parsed.url.trim() ? parsed.url.trim() : undefined
  const branch = typeof parsed.headRefName === "string" && parsed.headRefName.trim() ? parsed.headRefName.trim() : undefined

  const failedChecks: PrCheckFailure[] = []
  let pendingChecks = 0
  const rollup = Array.isArray(parsed.statusCheckRollup) ? parsed.statusCheckRollup : []
  for (const raw of rollup) {
    if (!raw || typeof raw !== "object") continue
    const item = raw as Record<string, unknown>
    const name = String(item.name ?? item.context ?? "").trim()
    if (!name) continue
    const conclusion = String(item.conclusion ?? "").toUpperCase()
    const status = String(item.status ?? item.state ?? "").toUpperCase()
    const checkUrl =
      typeof item.detailsUrl === "string"
        ? item.detailsUrl
        : typeof item.targetUrl === "string"
          ? item.targetUrl
          : undefined
    if (FAILING_CONCLUSIONS.has(conclusion) || FAILING_CONCLUSIONS.has(status)) {
      failedChecks.push({ name, conclusion: conclusion || status, url: checkUrl })
      continue
    }
    if (!conclusion && PENDING_STATES.has(status)) {
      pendingChecks += 1
    }
  }

  const reviewNotes: PrReviewNote[] = []
  const pushNote = (author: unknown, body: unknown, state?: unknown) => {
    const text = typeof body === "string" ? body.trim() : ""
    if (!text) return
    const login =
      author && typeof author === "object" && typeof (author as { login?: unknown }).login === "string"
        ? (author as { login: string }).login
        : "reviewer"
    if (/\[bot\]$/i.test(login)) return
    reviewNotes.push({
      author: login,
      state: typeof state === "string" && state ? state : undefined,
      body: text.length > 600 ? `${text.slice(0, 600)}…` : text,
    })
  }

  const reviews = Array.isArray(parsed.reviews) ? parsed.reviews : []
  for (const raw of reviews) {
    if (!raw || typeof raw !== "object") continue
    const item = raw as Record<string, unknown>
    pushNote(item.author, item.body, item.state)
  }

  const comments = Array.isArray(parsed.comments) ? parsed.comments : []
  for (const raw of comments.slice(-6)) {
    if (!raw || typeof raw !== "object") continue
    const item = raw as Record<string, unknown>
    pushNote(item.author, item.body)
  }

  return {
    number,
    title,
    url,
    branch,
    failedChecks,
    pendingChecks,
    reviewNotes: reviewNotes.slice(-8),
  }
}

export function prDetailToFeedback(detail: {
  number: number
  title: string
  url?: string
  branch?: string
  pending_checks: number
  failed_checks: Array<{ name: string; conclusion: string; status: string; url?: string }>
  review_notes: Array<{ author: string; state?: string; body: string }>
}): PrFeedback {
  return {
    number: detail.number,
    title: detail.title,
    url: detail.url || undefined,
    branch: detail.branch || undefined,
    failedChecks: detail.failed_checks.map((item) => ({
      name: item.name,
      conclusion: item.conclusion || item.status || "FAILURE",
      url: item.url,
    })),
    pendingChecks: detail.pending_checks,
    reviewNotes: detail.review_notes.map((note) => ({
      author: note.author,
      state: note.state,
      body: note.body,
    })),
  }
}

export function formatPrFeedbackPrompt(feedback: PrFeedback, isZh: boolean): string | undefined {
  if (feedback.failedChecks.length === 0 && feedback.reviewNotes.length === 0) return undefined
  const lines: string[] = [
    isZh
      ? `请针对当前 PR #${feedback.number}（${feedback.title}）的失败检查与评审意见逐项排查并修复：`
      : `Please investigate and fix the failing checks and review feedback on PR #${feedback.number} (${feedback.title}):`,
  ]
  if (feedback.url) lines.push(`PR: ${feedback.url}`)
  if (feedback.failedChecks.length > 0) {
    lines.push("")
    lines.push(isZh ? "### 失败的 CI 检查" : "### Failing CI Checks")
    for (const check of feedback.failedChecks) {
      lines.push(`- ${check.name} (${check.conclusion})${check.url ? ` — ${check.url}` : ""}`)
    }
    lines.push(
      isZh
        ? "请先用 `gh run view --log-failed` 查看具体报错日志，修复根因后运行对应测试确认通过。"
        : "Inspect failure logs via `gh run view --log-failed`, fix the root cause, and re-run the relevant tests.",
    )
  }
  if (feedback.reviewNotes.length > 0) {
    lines.push("")
    lines.push(isZh ? "### PR 评审意见" : "### Review Comments")
    for (const note of feedback.reviewNotes) {
      const tag = note.state ? ` [${note.state}]` : ""
      lines.push(`- @${note.author}${tag}: ${note.body}`)
    }
  }
  return lines.join("\n")
}

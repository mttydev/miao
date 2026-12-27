export type GuardrailTier = "ask" | "assist" | "full" | "plan"

export function parseGuardrailTier(raw: string | null | undefined): GuardrailTier {
  if (raw === "ask" || raw === "assist" || raw === "full" || raw === "plan") return raw
  return "ask"
}

export type GuardrailConfig = {
  mode: "build" | "plan"
  autoApprove: boolean
  sandbox: boolean
}

/**
 * Resolves the unified permission tier from session mode, auto-approve flag, and OS sandbox state.
 */
export function resolveGuardrailTier(
  mode: "build" | "plan",
  autoApprove: boolean,
  sandbox = true,
): GuardrailTier {
  if (mode === "plan") return "plan"
  if (!autoApprove) return "ask"
  if (sandbox) return "assist"
  return "full"
}

/**
 * Maps a selected permission tier back into engine `(mode, autoApprove, sandbox)` writes.
 */
export function guardrailToEngineSettings(tier: GuardrailTier): GuardrailConfig {
  if (tier === "plan") return { mode: "plan", autoApprove: false, sandbox: true }
  if (tier === "assist") return { mode: "build", autoApprove: true, sandbox: true }
  if (tier === "full") return { mode: "build", autoApprove: true, sandbox: false }
  return { mode: "build", autoApprove: false, sandbox: true }
}

/**
 * Formats the desktop window title with an attention/unread counter badge.
 */
export function formatWindowTitle(attentionCount: number, baseTitle = "miao"): string {
  if (!Number.isFinite(attentionCount) || attentionCount <= 0) return baseTitle
  return `(${Math.floor(attentionCount)}) ${baseTitle}`
}

/**
 * Builds a CLI command to resume the current desktop session from `miao` CLI or `mtty`.
 */
export function buildResumeInCliCommand(sessionId?: string): string {
  const clean = sessionId?.trim().replace(/[^a-zA-Z0-9._-]/g, "")
  if (!clean) return "miao"
  return `miao --session ${clean}`
}

/**
 * Builds a shell command to open `mtty` in the current workspace and immediately
 * hand off the active session into `miao --session <id>`.
 */
export function buildResumeInMttyCommand(workspace?: string, sessionId?: string): string {
  const resume = buildResumeInCliCommand(sessionId)
  const dir = workspace?.trim() ?? ""
  if (!dir || /[;&|`$\r\n]/.test(dir)) return `mtty -- ${resume}`
  const quoted = `"${dir.replaceAll('"', '\\"')}"`
  return `mtty --cwd ${quoted} -- ${resume}`
}

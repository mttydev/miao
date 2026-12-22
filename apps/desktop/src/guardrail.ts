export type GuardrailTier = "plan" | "ask" | "auto"

export type GuardrailConfig = {
  mode: "build" | "plan"
  autoApprove: boolean
}

/**
 * Resolves the unified 3-tier permission guardrail from session mode + auto-approve flag.
 */
export function resolveGuardrailTier(mode: "build" | "plan", autoApprove: boolean): GuardrailTier {
  if (mode === "plan") return "plan"
  if (autoApprove) return "auto"
  return "ask"
}

/**
 * Maps a selected 3-tier guardrail back into engine `(mode, autoApprove)` writes.
 */
export function guardrailToEngineSettings(tier: GuardrailTier): GuardrailConfig {
  if (tier === "plan") return { mode: "plan", autoApprove: false }
  if (tier === "auto") return { mode: "build", autoApprove: true }
  return { mode: "build", autoApprove: false }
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

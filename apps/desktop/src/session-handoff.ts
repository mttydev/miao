/**
 * Portable Live Session Hibernation & Cross-Device Handoff helpers.
 *
 * Packages a Session's transcript digest, durable recap, Git branch/HEAD,
 * and uncommitted working-tree patch into a SHA-256-sealed `.miao-handoff.json`
 * bundle that can be restored cleanly on another workstation.
 */

export const HANDOFF_SCHEMA = "miao.handoff.v1" as const
const MAX_PATCH_CHARS = 512 * 1024
const MAX_MESSAGES = 30
const MAX_MESSAGE_CHARS = 4_000

export type HandoffMessage = {
  role: "user" | "assistant"
  text: string
}

export type HandoffBundlePayload = {
  schema: typeof HANDOFF_SCHEMA
  exportedAtMs: number
  sourceHost?: string
  sessionId: string
  title: string
  workspace?: string
  git?: {
    branch?: string
    headSha?: string
    changedFiles: string[]
    dirtyPatch?: string
    patchTruncated?: boolean
  }
  recap?: string
  messages: HandoffMessage[]
}

export type MiaoHandoffBundle = HandoffBundlePayload & {
  sha256: string
}

export function buildMobileHandoffUrl(input: {
  hubUrl?: string
  hostName?: string | null
  sessionId?: string
  universal?: boolean
}): string {
  const hub = (input.hubUrl?.trim() || "https://hub.miao.biz").replace(/\/+$/, "")
  const params = new URLSearchParams()
  if (input.hostName?.trim()) params.set("host", input.hostName.trim())
  if (input.sessionId?.trim()) params.set("session", input.sessionId.trim())
  if (!input.universal) {
    params.set("hub", hub)
    return `miao://remote?${params.toString()}`
  }
  const qs = params.toString()
  return qs ? `${hub}/remote?${qs}` : `${hub}/remote`
}

async function sha256Hex(text: string): Promise<string> {
  const data = new TextEncoder().encode(text)
  const digest = await crypto.subtle.digest("SHA-256", data)
  return Array.from(new Uint8Array(digest))
    .map((b) => b.toString(16).padStart(2, "0"))
    .join("")
}

export function clampHandoffPayload(input: {
  sessionId: string
  title: string
  workspace?: string
  sourceHost?: string
  recap?: string
  messages: HandoffMessage[]
  branch?: string
  headSha?: string
  changedFiles?: string[]
  dirtyPatch?: string
}): HandoffBundlePayload {
  const trimmedMessages = input.messages
    .filter((m) => m.text.trim().length > 0)
    .slice(-MAX_MESSAGES)
    .map((m) => ({
      role: m.role,
      text: m.text.length > MAX_MESSAGE_CHARS ? `${m.text.slice(0, MAX_MESSAGE_CHARS)}…` : m.text,
    }))

  let dirtyPatch = input.dirtyPatch
  let patchTruncated = false
  if (dirtyPatch && dirtyPatch.length > MAX_PATCH_CHARS) {
    dirtyPatch = undefined
    patchTruncated = true
  }

  return {
    schema: HANDOFF_SCHEMA,
    exportedAtMs: Date.now(),
    ...(input.sourceHost ? { sourceHost: input.sourceHost } : {}),
    sessionId: input.sessionId,
    title: input.title.trim() || "Migrated Session",
    ...(input.workspace ? { workspace: input.workspace } : {}),
    ...(input.branch || input.headSha || (input.changedFiles && input.changedFiles.length > 0) || dirtyPatch
      ? {
          git: {
            ...(input.branch ? { branch: input.branch } : {}),
            ...(input.headSha ? { headSha: input.headSha } : {}),
            changedFiles: (input.changedFiles ?? []).slice(0, 100),
            ...(dirtyPatch ? { dirtyPatch } : {}),
            ...(patchTruncated ? { patchTruncated: true } : {}),
          },
        }
      : {}),
    ...(input.recap?.trim() ? { recap: input.recap.trim() } : {}),
    messages: trimmedMessages,
  }
}

export async function sealHandoffBundle(payload: HandoffBundlePayload): Promise<MiaoHandoffBundle> {
  const canonical = JSON.stringify(payload)
  const sha256 = await sha256Hex(canonical)
  return { ...payload, sha256 }
}

export async function parseAndVerifyHandoffBundle(raw: string): Promise<MiaoHandoffBundle> {
  let parsed: unknown
  try {
    parsed = JSON.parse(raw)
  } catch {
    throw new Error("Invalid JSON in handoff bundle")
  }
  if (!parsed || typeof parsed !== "object") {
    throw new Error("Handoff bundle must be a JSON object")
  }
  const obj = parsed as Record<string, unknown>
  if (obj.schema !== HANDOFF_SCHEMA) {
    throw new Error(`Unsupported handoff bundle schema: ${String(obj.schema ?? "unknown")}`)
  }
  if (typeof obj.sha256 !== "string" || obj.sha256.length !== 64) {
    throw new Error("Handoff bundle is missing a valid SHA-256 integrity seal")
  }
  const { sha256, ...rest } = obj
  const expected = await sha256Hex(JSON.stringify(rest))
  if (expected !== sha256) {
    throw new Error("Handoff bundle SHA-256 verification failed (file was modified or corrupted)")
  }
  return obj as unknown as MiaoHandoffBundle
}

export function buildRestoredSessionPrompt(
  bundle: MiaoHandoffBundle,
  patchApplied: boolean,
  isZh: boolean,
): string {
  const lines: string[] = [
    isZh
      ? "以下会话已从另一台设备活体迁移至当前工作区，请接续原有上下文继续协助用户："
      : "This session was live-migrated from another device into this workspace. Resume cleanly from the context below:",
    "<migrated-session-bundle>",
    `Origin Session: ${bundle.sessionId} (${bundle.title})`,
  ]
  if (bundle.sourceHost) lines.push(`Origin Host: ${bundle.sourceHost}`)
  if (bundle.git) {
    lines.push(
      `Origin Git: ${bundle.git.branch ?? "HEAD"} @ ${bundle.git.headSha ?? "unknown"} (${bundle.git.changedFiles.length} changed file(s), working-tree patch ${patchApplied ? "applied" : "not applied"})`,
    )
  }
  if (bundle.recap) {
    lines.push("", "### Session Recap", bundle.recap)
  }
  if (bundle.messages.length > 0) {
    lines.push("", "### Recent Conversation")
    for (const msg of bundle.messages.slice(-12)) {
      lines.push(`[${msg.role.toUpperCase()}]: ${msg.text}`)
    }
  }
  lines.push("</migrated-session-bundle>")
  lines.push(
    isZh
      ? "请先简要确认你已掌握迁移后的状态与当前未完成事项，然后等待我的下一步指令。"
      : "Briefly confirm you have absorbed the migrated state and any open next steps, then await my next instruction.",
  )
  return lines.join("\n")
}

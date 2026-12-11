export interface LanUploadCandidate {
  uploadUrl: string
  healthUrl: string
}

export const DEFAULT_RELAY_CHUNK_BYTES = 48 * 1024
export const MAX_RELAY_CHUNK_BYTES = 64 * 1024
export const FOREGROUND_DIRECT_UPLOAD_MAX_BYTES = 10 * 1024 * 1024

export function isVirtualBridgeHost(host: string): boolean {
  const h = host.trim().toLowerCase()
  if (!h || h === "localhost" || h === "127.0.0.1" || h === "::1") return true
  if (h.startsWith("169.254.") || h.startsWith("198.18.") || h.startsWith("198.19.") || h.startsWith("100.64.")) {
    return true
  }
  if (h.startsWith("172.")) {
    const second = Number.parseInt(h.split(".")[1] ?? "", 10)
    if (Number.isFinite(second) && second >= 16 && second <= 31) return true
  }
  return false
}

export function selectLanUploadCandidates(rawUrls: string[]): LanUploadCandidate[] {
  const seen = new Set<string>()
  const out: LanUploadCandidate[] = []
  for (const raw of rawUrls) {
    const trimmed = raw.trim()
    if (!trimmed || seen.has(trimmed)) continue
    seen.add(trimmed)
    let parsed: URL
    try {
      parsed = new URL(trimmed)
    } catch {
      continue
    }
    if (parsed.protocol !== "http:" && parsed.protocol !== "https:") continue
    if (isVirtualBridgeHost(parsed.hostname)) continue
    const portPart = parsed.port ? `:${parsed.port}` : ""
    out.push({
      uploadUrl: trimmed,
      healthUrl: `${parsed.protocol}//${parsed.hostname}${portPart}/health`,
    })
  }
  return out
}

export function clampRelayChunkSize(requested?: number | null): number {
  const value = requested ?? DEFAULT_RELAY_CHUNK_BYTES
  return Math.max(8 * 1024, Math.min(MAX_RELAY_CHUNK_BYTES, value))
}

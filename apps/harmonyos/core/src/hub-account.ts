export interface PairingInvitation {
  hubURL: string
  hostID: string
  runtimeID: string
  pairingID: string
  hostPublicKey: string
  expiresAt: number
}

export function parsePairingLink(raw: string): PairingInvitation | null {
  try {
    const uri = new URL(raw.trim())
    if (uri.protocol !== "miao:" || uri.hostname !== "pair") return null
    const hubURL = uri.searchParams.get("hub")?.trim() ?? ""
    const hostID = uri.searchParams.get("host")?.trim() ?? ""
    const runtimeID = uri.searchParams.get("runtime")?.trim() ?? ""
    const pairingID = uri.searchParams.get("pairing")?.trim() ?? ""
    const hostPublicKey = uri.searchParams.get("key")?.trim() ?? ""
    const expiresAt = Number(uri.searchParams.get("exp") ?? "0")
    if (!hubURL || !hostID || !runtimeID || !pairingID || !hostPublicKey) return null
    return { hubURL, hostID, runtimeID, pairingID, hostPublicKey, expiresAt }
  } catch {
    return null
  }
}

export interface HubDirectoryHost {
  hostID: string
  runtimeID: string | null
  label: string
  publicKey: string
  online: boolean
  revokedAt: number | null
}

export function buildOAuthExchangePayload(code: string): string {
  return JSON.stringify({ code, client: "harmonyos" })
}

export function buildSlashSuggestions(
  draft: string,
  advertised: { name: string; description: string }[],
): { command: string; description: string; isInspection: boolean }[] {
  const trimmed = draft.trimStart()
  if (!trimmed.startsWith("/") || trimmed.includes(" ") || trimmed.includes("\n")) return []
  const needle = trimmed.toLowerCase()
  const builtIns = [
    { command: "/agent", description: "切换智能体模式（build / plan）", isInspection: false },
    { command: "/diff", description: "查看当前工作区变更", isInspection: false },
    { command: "/model", description: "切换当前终端或会话模型", isInspection: false },
    { command: "/usage", description: "查看智能体剩余用量限额", isInspection: true },
  ]
  const extra = advertised.map((c) => {
    const command = c.name.startsWith("/") ? c.name : `/${c.name}`
    return { command, description: c.description, isInspection: command === "/usage" }
  })
  const seen = new Set<string>()
  return [...builtIns, ...extra]
    .filter((item) => {
      const k = item.command.toLowerCase()
      if (seen.has(k)) return false
      seen.add(k)
      return k.startsWith(needle)
    })
    .sort((a, b) => a.command.toLowerCase().localeCompare(b.command.toLowerCase()))
}

import type { EngineModelRow } from "@miao/app"
import type { MiaoAccountStatus } from "./providers-modal"

export type WalletSummary = {
  symbol: string
  remaining?: number
  used: number
  limit?: number
  usedPct?: number
  pillText: string
  headlineLabel: string
  headlineAmount: string
  detailText: string
}

export function currencySymbol(currency?: string): string {
  const normalized = (currency ?? "CNY").trim().toUpperCase()
  if (normalized === "CNY" || normalized === "RMB") return "¥"
  if (normalized === "EUR") return "€"
  if (normalized === "USD") return "$"
  return `${normalized} `
}

function formatWalletNumber(amount: number): string {
  if (!Number.isFinite(amount) || amount <= 0) return "0.00"
  if (amount < 0.01) return amount.toFixed(4)
  return amount.toFixed(2)
}

export function summarizeMiaoWallet(wallet: MiaoAccountStatus, isZh: boolean): WalletSummary {
  const symbol = currencySymbol(wallet.currency)
  const used = Number.isFinite(wallet.used) ? Math.max(0, wallet.used) : 0
  const hasLimit = typeof wallet.limit === "number" && Number.isFinite(wallet.limit) && wallet.limit >= 0
  const limit = hasLimit ? wallet.limit! : undefined
  const remaining = limit !== undefined ? Math.max(0, limit - used) : undefined
  const usedPct = limit !== undefined && limit > 0 ? Math.min(100, Math.max(0, (used / limit) * 100)) : undefined

  if (remaining !== undefined && limit !== undefined) {
    const remainingText = `${symbol}${formatWalletNumber(remaining)}`
    return {
      symbol,
      remaining,
      used,
      limit,
      usedPct,
      pillText: remainingText,
      headlineLabel: isZh ? "可用余额" : "Available balance",
      headlineAmount: remainingText,
      detailText: isZh
        ? `已用 ${symbol}${formatWalletNumber(used)} / 总额度 ${symbol}${formatWalletNumber(limit)}`
        : `Used ${symbol}${formatWalletNumber(used)} / Limit ${symbol}${formatWalletNumber(limit)}`,
    }
  }

  const usedText = `${symbol}${formatWalletNumber(used)}`
  return {
    symbol,
    used,
    pillText: isZh ? `已用 ${usedText}` : `Used ${usedText}`,
    headlineLabel: isZh ? "累计已用" : "Total spent",
    headlineAmount: usedText,
    detailText: isZh ? "按量计费 · 免配 API Key" : "Pay-as-you-go · Zero API key setup",
  }
}

export function pickAutoSyncedWalletModel(
  wallet: MiaoAccountStatus | undefined,
  models: EngineModelRow[],
  currentModelValue: string,
  rowValue: (row: EngineModelRow) => string,
  forceSelect = false,
): string | undefined {
  if (!wallet?.connected || models.length === 0) return undefined
  const current = currentModelValue.trim()
  const currentExists = Boolean(current) && models.some((row) => rowValue(row) === current)
  if (!forceSelect && currentExists) return undefined

  const miaoRows = models.filter((row) => {
    const val = rowValue(row).toLowerCase()
    const provider = String(row.provider ?? "").toLowerCase()
    return provider === "miao-cn" || val.startsWith("miao-cn/")
  })
  if (miaoRows.length === 0) return undefined

  for (const preferred of wallet.models) {
    const needle = preferred.trim().toLowerCase()
    if (!needle) continue
    const match = miaoRows.find((row) => {
      const id = String(row.id ?? "").toLowerCase()
      const val = rowValue(row).toLowerCase()
      return id === needle || val === `miao-cn/${needle}` || val.endsWith(`/${needle}`)
    })
    if (match) return rowValue(match)
  }

  return rowValue(miaoRows[0])
}

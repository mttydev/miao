import type { EngineModelRow } from "@miao/app"
import type { MiaoAccountStatus } from "./providers-modal"

const WALLET_CACHE_KEY = "miao.desktop.walletCache.v1"

export function readCachedMiaoWallet(): MiaoAccountStatus | undefined {
  try {
    const raw = sessionStorage.getItem(WALLET_CACHE_KEY)
    if (!raw) return undefined
    const parsed = JSON.parse(raw) as Partial<MiaoAccountStatus>
    if (!parsed || typeof parsed.connected !== "boolean" || !parsed.connected) return undefined
    return {
      connected: true,
      user_name: typeof parsed.user_name === "string" ? parsed.user_name : null,
      hub_url: typeof parsed.hub_url === "string" ? parsed.hub_url : "https://hub.miao.biz",
      currency: typeof parsed.currency === "string" ? parsed.currency : "CNY",
      used: typeof parsed.used === "number" && Number.isFinite(parsed.used) ? parsed.used : 0,
      limit: typeof parsed.limit === "number" && Number.isFinite(parsed.limit) ? parsed.limit : null,
      models: Array.isArray(parsed.models) ? parsed.models.filter((m): m is string => typeof m === "string") : [],
      topup_url: typeof parsed.topup_url === "string" ? parsed.topup_url : "https://miao.biz/zh/account/topup/",
      source: typeof parsed.source === "string" ? parsed.source : "cached",
      newly_synced: false,
    }
  } catch {
    return undefined
  }
}

export function writeCachedMiaoWallet(wallet: MiaoAccountStatus | undefined): void {
  try {
    if (wallet?.connected) {
      sessionStorage.setItem(WALLET_CACHE_KEY, JSON.stringify({ ...wallet, newly_synced: false }))
    } else {
      sessionStorage.removeItem(WALLET_CACHE_KEY)
    }
  } catch {
    // Ignore restricted storage.
  }
}

/**
 * Returns true when the active model is routed through miao.biz (`miao-cn`) and
 * the connected wallet has a finite prepaid limit whose remaining balance is <= 0.
 */
export function isMiaoWalletDepleted(
  wallet: MiaoAccountStatus | undefined,
  activeProvider: string | undefined,
): boolean {
  if (!wallet?.connected) return false
  if ((activeProvider ?? "").trim().toLowerCase() !== "miao-cn") return false
  if (typeof wallet.limit !== "number" || !Number.isFinite(wallet.limit) || wallet.limit < 0) return false
  const used = Number.isFinite(wallet.used) ? Math.max(0, wallet.used) : 0
  return wallet.limit - used <= 1e-6
}

export function isQuotaExhaustedMessage(message: string | undefined): boolean {
  if (!message) return false
  const lower = message.toLowerCase()
  return (
    lower.includes("quota_exceeded") ||
    lower.includes("insufficient_quota") ||
    lower.includes("insufficient balance") ||
    lower.includes("余额不足") ||
    lower.includes("余额为 ¥0.00") ||
    lower.includes("balance is ¥0.00")
  )
}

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
    const provider = String(row.route_id ?? row.provider ?? row.protocol ?? "").toLowerCase()
    const modelKey = String(row.model_key ?? "").toLowerCase()
    return provider === "miao-cn" || val.startsWith("miao-cn/") || modelKey.startsWith("miao-cn/")
  })
  if (miaoRows.length === 0) return undefined

  for (const preferred of wallet.models) {
    const needle = preferred.trim().toLowerCase()
    if (!needle) continue
    const match = miaoRows.find((row) => {
      const id = String(row.model ?? row.id ?? "").toLowerCase()
      const modelKey = String(row.model_key ?? "").toLowerCase()
      const val = rowValue(row).toLowerCase()
      return (
        id === needle ||
        val === `miao-cn/${needle}` ||
        val.endsWith(`/${needle}`) ||
        modelKey === `miao-cn/${needle}` ||
        modelKey.endsWith(`/${needle}`)
      )
    })
    if (match) return rowValue(match)
  }

  return rowValue(miaoRows[0])
}

export type MiaoPricingWindow = {
  isPeak: boolean
  shortLabel: string
  badgeLabel: string
  nextChangeText: string
  tooltip: string
}

/**
 * Volcengine Ark / miao.biz peak & off-peak window in Beijing Time (UTC+8).
 * Peak: Mon-Fri 09:00-12:00 and 14:00-18:00 UTC+8 (no China public-holiday exemption).
 * Off-peak: all other hours and weekends (50% of peak rate on DeepSeek-V4.1-Flash).
 */
export function getMiaoPricingWindow(now: Date = new Date(), isZh = true): MiaoPricingWindow {
  const bj = new Date(now.getTime() + 8 * 3_600_000)
  const day = bj.getUTCDay() // 0 = Sun, 1..5 = Mon..Fri, 6 = Sat
  const hour = bj.getUTCHours()
  const isWeekday = day >= 1 && day <= 5
  const isPeak = isWeekday && ((hour >= 9 && hour < 12) || (hour >= 14 && hour < 18))

  let nextChangeText: string
  if (isWeekday && hour >= 9 && hour < 12) {
    nextChangeText = isZh ? "12:00 切谷时" : "Off-peak at 12:00 UTC+8"
  } else if (isWeekday && hour >= 14 && hour < 18) {
    nextChangeText = isZh ? "18:00 切谷时" : "Off-peak at 18:00 UTC+8"
  } else if (isWeekday && hour < 9) {
    nextChangeText = isZh ? "09:00 切峰时" : "Peak at 09:00 UTC+8"
  } else if (isWeekday && hour >= 12 && hour < 14) {
    nextChangeText = isZh ? "14:00 切峰时" : "Peak at 14:00 UTC+8"
  } else if (day === 5 || day === 6 || day === 0) {
    nextChangeText = isZh ? "周一 09:00 切峰时" : "Peak Mon 09:00 UTC+8"
  } else {
    nextChangeText = isZh ? "明日 09:00 切峰时" : "Peak tomorrow 09:00 UTC+8"
  }

  const shortLabel = isPeak ? (isZh ? "峰" : "Peak") : isZh ? "谷" : "Off"
  const badgeLabel = isPeak ? (isZh ? "峰时" : "Peak") : isZh ? "谷时·半价" : "Off-Peak · 50%"
  const tooltip = isPeak
    ? isZh
      ? `当前峰时 · DeepSeek-V4.1-Flash 输入 ¥1.50 / 输出 ¥6.00（7.5折起）· ${nextChangeText}（工作日 09:00–12:00、14:00–18:00 为峰时）`
      : `Peak window · DeepSeek-V4.1-Flash ¥1.50 in / ¥6.00 out (from 25% off) · ${nextChangeText} (Mon–Fri 09:00–12:00 & 14:00–18:00 UTC+8)`
    : isZh
      ? `当前谷时（半价）· DeepSeek-V4.1-Flash 输入 ¥0.75 / 输出 ¥3.00（7.5折起）· ${nextChangeText}（工作日 09:00–12:00、14:00–18:00 为峰时）`
      : `Off-peak window (50% off peak) · DeepSeek-V4.1-Flash ¥0.75 in / ¥3.00 out (from 25% off) · ${nextChangeText}`

  return { isPeak, shortLabel, badgeLabel, nextChangeText, tooltip }
}

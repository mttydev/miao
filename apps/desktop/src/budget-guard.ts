export type SessionBudgetGuard = {
  enabled: boolean
  limit: number
  currency: string
}

export type BudgetStatus = "off" | "ok" | "warn" | "exceeded"

const BUDGET_STORAGE_KEY = "miao.desktop.sessionBudgetGuard.v1"

export function loadSessionBudgetGuard(
  defaultCurrency: string,
  storage: Pick<Storage, "getItem"> = localStorage,
): SessionBudgetGuard {
  const fallback: SessionBudgetGuard = {
    enabled: false,
    limit: defaultCurrency === "CNY" ? 5 : 2,
    currency: defaultCurrency,
  }
  try {
    const raw = storage.getItem(BUDGET_STORAGE_KEY)
    if (!raw) return fallback
    const parsed = JSON.parse(raw) as Partial<SessionBudgetGuard>
    const limit = typeof parsed.limit === "number" && Number.isFinite(parsed.limit) && parsed.limit > 0
      ? parsed.limit
      : fallback.limit
    const currency = typeof parsed.currency === "string" && parsed.currency.trim()
      ? parsed.currency.trim().toUpperCase()
      : fallback.currency
    return {
      enabled: Boolean(parsed.enabled),
      limit,
      currency,
    }
  } catch {
    return fallback
  }
}

export function saveSessionBudgetGuard(
  guard: SessionBudgetGuard,
  storage: Pick<Storage, "setItem"> = localStorage,
) {
  try {
    storage.setItem(BUDGET_STORAGE_KEY, JSON.stringify(guard))
  } catch {}
}

export function evaluateBudgetStatus(
  spent: number,
  guard: SessionBudgetGuard,
): { status: BudgetStatus; percent: number } {
  if (!guard.enabled || guard.limit <= 0) {
    return { status: "off", percent: 0 }
  }
  const ratio = Math.max(0, spent) / guard.limit
  const percent = Math.min(100, Math.round(ratio * 100))
  if (ratio >= 1) return { status: "exceeded", percent: 100 }
  if (ratio >= 0.8) return { status: "warn", percent }
  return { status: "ok", percent }
}

import type { EnginePlanQuota, EngineQuotaWindow, EngineSessionStateDocument, EngineTodoItem } from "@miao/app"

/**
 * Unwrap persisted todos from the engine `state` document.
 * `crates/miao-engine/src/state.rs` stores `todowrite` as `{ todos: [...] }`
 * inside `state.todos.value`; accept a bare array too for backwards safety.
 */
export function extractSessionTodos(doc: EngineSessionStateDocument | undefined): EngineTodoItem[] {
  const value = doc?.todos?.value
  if (Array.isArray(value)) return value
  if (value && typeof value === "object" && Array.isArray(value.todos)) return value.todos
  return []
}

/** Count incomplete steps for tab & header badges so finished checklists clear automatically. */
export function countOpenTodos(todos: ReadonlyArray<EngineTodoItem>): number {
  return todos.filter((item) => item.status !== "completed" && item.status !== "cancelled").length
}

export const PLAN_PROVIDERS = new Set(["zhipuai-coding-plan", "zai", "z-ai", "opencode-go", "commandcode"])

export function normalizeProviderId(raw?: string | null): string | undefined {
  if (!raw) return undefined
  const head = raw.split(" · ")[0]?.trim().toLowerCase()
  return head || undefined
}

export function formatQuotaProviderTitle(provider: { provider?: string; label?: string }): string {
  const name = (provider.provider ?? "").trim()
  const label = (provider.label ?? "").trim()
  if (!name) return label || "plan"
  if (label && label !== "default" && label !== name) return `${name} · ${label}`
  return name
}

function formatPlanFigure(value: number): string {
  return Number.isInteger(value) ? String(value) : value.toFixed(1)
}

export function formatQuotaAmount(win: EngineQuotaWindow): string | undefined {
  if (win.unit === "percent") return undefined
  const used = typeof win.used === "number" && Number.isFinite(win.used) ? win.used : undefined
  const limit = typeof win.limit === "number" && Number.isFinite(win.limit) ? win.limit : undefined
  if (used !== undefined && limit !== undefined) return `${formatPlanFigure(used)} / ${formatPlanFigure(limit)}`
  if (used !== undefined) return formatPlanFigure(used)
  if (limit !== undefined) return `/ ${formatPlanFigure(limit)}`
  return undefined
}

export type WalletBalanceSource = {
  connected: boolean
  user_name?: string | null
  currency?: string
  used?: number
  limit?: number | null
}

export function resolveProviderMeters(
  quota: EnginePlanQuota | undefined,
  activeProvider?: string | null,
  miaoWallet?: WalletBalanceSource,
) {
  const activeId = normalizeProviderId(activeProvider)
  const providers = quota?.providers ?? []
  const allPlanRows = providers.filter((p) => Array.isArray(p.windows) && p.windows.length > 0)
  const matchingPlanRows = activeId
    ? allPlanRows.filter((p) => normalizeProviderId(p.provider) === activeId)
    : allPlanRows
  const engineBalanceRows = activeId
    ? providers.filter((p) => normalizeProviderId(p.provider) === activeId && Array.isArray(p.balances) && p.balances.length > 0)
    : []
  const isMiaoCn = activeId === "miao-cn" || activeId === "miao-biz"
  const syntheticWalletRows: NonNullable<EnginePlanQuota["providers"]> =
    engineBalanceRows.length === 0 && isMiaoCn && miaoWallet?.connected
      ? [
          {
            provider: activeId,
            label: miaoWallet.user_name?.trim() || "miao.biz",
            plan: "",
            windows: [],
            balances: [
              {
                currency: (miaoWallet.currency || "CNY").trim().toUpperCase(),
                amount:
                  typeof miaoWallet.limit === "number" && Number.isFinite(miaoWallet.limit)
                    ? Math.max(0, miaoWallet.limit - (miaoWallet.used ?? 0))
                    : Math.max(0, miaoWallet.used ?? 0),
                used: typeof miaoWallet.used === "number" && Number.isFinite(miaoWallet.used) ? Math.max(0, miaoWallet.used) : 0,
                total:
                  typeof miaoWallet.limit === "number" && Number.isFinite(miaoWallet.limit)
                    ? Math.max(0, miaoWallet.limit)
                    : undefined,
              },
            ],
          },
        ]
      : []
  const matchingBalanceRows = engineBalanceRows.length > 0 ? engineBalanceRows : syntheticWalletRows
  const isPlanProvider = Boolean(activeId && (PLAN_PROVIDERS.has(activeId) || matchingPlanRows.length > 0))
  const showPlanQuotaCard = isPlanProvider || (!activeId && allPlanRows.length > 0)
  return {
    activeId,
    allPlanRows,
    matchingPlanRows,
    matchingBalanceRows,
    isPlanProvider,
    showPlanQuotaCard,
  }
}

import type { EnginePlanQuota, EngineQuotaWindow } from "@miao/app"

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

export function resolveProviderMeters(quota: EnginePlanQuota | undefined, activeProvider?: string | null) {
  const activeId = normalizeProviderId(activeProvider)
  const providers = quota?.providers ?? []
  const allPlanRows = providers.filter((p) => Array.isArray(p.windows) && p.windows.length > 0)
  const matchingPlanRows = activeId
    ? allPlanRows.filter((p) => normalizeProviderId(p.provider) === activeId)
    : allPlanRows
  const matchingBalanceRows = activeId
    ? providers.filter((p) => normalizeProviderId(p.provider) === activeId && Array.isArray(p.balances) && p.balances.length > 0)
    : []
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

import type { EngineHourlyModel, EngineModelRow } from "@miao/app"

export const LAST_MODEL_KEY = "miao.desktop.lastModel"
export const MODEL_HISTORY_KEY = "miao.desktop.modelHistory"
const MAX_MODEL_HISTORY = 60

export type StoredModelBinding = {
  value: string
  protocol: string
  model: string
  route_id?: string
  model_key?: string
  provider?: string
  label: string
  lastUsedAt: number
  useCount: number
}

export function rowValue(row: EngineModelRow): string {
  return `${String(row.protocol ?? "")}|${String(row.model ?? "")}|${String(row.route_id ?? "")}`
}

export function splitProviderAndModel(raw: string): { provider?: string; model: string } {
  const slash = raw.indexOf("/")
  if (slash <= 0 || slash === raw.length - 1) return { model: raw }
  return { provider: raw.slice(0, slash), model: raw.slice(slash + 1) }
}

export function bindingFromCatalogRow(row: EngineModelRow, now = Date.now()): StoredModelBinding | undefined {
  const model = typeof row.model === "string" ? row.model.trim() : ""
  const protocol = typeof row.protocol === "string" ? row.protocol.trim() : ""
  if (!model || !protocol) return undefined
  const routeId = typeof row.route_id === "string" && row.route_id.trim() ? row.route_id.trim() : undefined
  const modelKey = typeof row.model_key === "string" && row.model_key.trim() ? row.model_key.trim() : undefined
  const parsed = splitProviderAndModel(modelKey ?? routeId ?? model)
  const provider =
    parsed.provider ??
    (typeof row.account === "string" && row.account.trim() ? row.account.trim() : undefined)
  return {
    value: rowValue(row),
    protocol,
    model,
    route_id: routeId,
    model_key: modelKey,
    provider,
    label: modelKey ?? model,
    lastUsedAt: now,
    useCount: 1,
  }
}

export function bindingFromValue(
  value: string,
  catalog: EngineModelRow[],
  fallback?: Partial<StoredModelBinding>,
  now = Date.now(),
): StoredModelBinding | undefined {
  const exact = catalog.find((row) => rowValue(row) === value)
  if (exact) return bindingFromCatalogRow(exact, now)
  const [protocolRaw, modelRaw, routeRaw] = value.split("|")
  const protocol = (protocolRaw ?? fallback?.protocol ?? "").trim()
  const model = (modelRaw ?? fallback?.model ?? "").trim()
  const routeId = (routeRaw ?? fallback?.route_id ?? "").trim() || undefined
  if (!model) return undefined
  const matched =
    catalog.find(
      (row) =>
        row.model === model &&
        (!protocol || row.protocol === protocol) &&
        (!routeId || row.route_id === routeId),
    ) ?? catalog.find((row) => row.model === model && (!protocol || row.protocol === protocol))
  if (matched) return bindingFromCatalogRow(matched, now)
  if (!protocol) return undefined
  const parsed = splitProviderAndModel(fallback?.model_key ?? routeId ?? model)
  return {
    value: `${protocol}|${model}|${routeId ?? ""}`,
    protocol,
    model,
    route_id: routeId,
    model_key: fallback?.model_key,
    provider: fallback?.provider ?? parsed.provider,
    label: fallback?.label ?? fallback?.model_key ?? model,
    lastUsedAt: now,
    useCount: fallback?.useCount ?? 1,
  }
}

export function resolveCatalogMatch(
  stored: Pick<StoredModelBinding, "protocol" | "model" | "route_id" | "model_key">,
  catalog: EngineModelRow[],
): EngineModelRow | undefined {
  if (catalog.length === 0) return undefined
  if (stored.model_key) {
    const byKey = catalog.find(
      (row) =>
        row.model_key === stored.model_key &&
        (!stored.route_id || row.route_id === stored.route_id),
    )
    if (byKey) return byKey
  }
  if (stored.route_id) {
    const byRoute = catalog.find(
      (row) =>
        row.model === stored.model &&
        row.protocol === stored.protocol &&
        row.route_id === stored.route_id,
    )
    if (byRoute) return byRoute
  }
  const byModelAndProtocol = catalog.find(
    (row) => row.model === stored.model && (!stored.protocol || row.protocol === stored.protocol),
  )
  if (byModelAndProtocol) return byModelAndProtocol
  return catalog.find((row) => row.model === stored.model || row.model_key === stored.model)
}

function historyIdentity(item: Pick<StoredModelBinding, "model_key" | "provider" | "model" | "protocol">): string {
  if (item.model_key) return `key:${item.model_key}`
  if (item.provider) return `pm:${item.provider}/${item.model}`
  return `mp:${item.protocol}|${item.model}`
}

export function upsertModelHistory(
  history: StoredModelBinding[],
  incoming: StoredModelBinding,
  incrementCount = true,
): StoredModelBinding[] {
  const id = historyIdentity(incoming)
  const existing = history.find((entry) => historyIdentity(entry) === id || entry.value === incoming.value)
  const merged: StoredModelBinding = existing
    ? {
        ...existing,
        ...incoming,
        provider: incoming.provider ?? existing.provider,
        model_key: incoming.model_key ?? existing.model_key,
        route_id: incoming.route_id ?? existing.route_id,
        label: incoming.model_key ?? existing.model_key ?? incoming.label ?? existing.label,
        lastUsedAt: Math.max(existing.lastUsedAt, incoming.lastUsedAt),
        useCount: incrementCount ? existing.useCount + 1 : Math.max(existing.useCount, incoming.useCount),
      }
    : incoming
  const rest = history.filter((entry) => entry !== existing && historyIdentity(entry) !== id)
  return [merged, ...rest]
    .sort((a, b) => b.lastUsedAt - a.lastUsedAt)
    .slice(0, MAX_MODEL_HISTORY)
}

export function mergeHistoryFromHourlyModels(
  history: StoredModelBinding[],
  hourlyModels: EngineHourlyModel[] | undefined,
  catalog: EngineModelRow[],
  now = Date.now(),
): StoredModelBinding[] {
  if (!Array.isArray(hourlyModels) || hourlyModels.length === 0) return history
  let next = history
  for (const row of hourlyModels) {
    const rawModel = typeof row.model === "string" ? row.model.trim() : ""
    if (!rawModel) continue
    const provider = typeof row.provider === "string" && row.provider.trim() ? row.provider.trim() : undefined
    const modelKey = provider && !rawModel.includes("/") ? `${provider}/${rawModel}` : rawModel
    const matched =
      catalog.find((c) => c.model_key === modelKey) ??
      catalog.find((c) => c.model === rawModel)
    const entry: StoredModelBinding = matched
      ? {
          ...(bindingFromCatalogRow(matched, now - 60_000) as StoredModelBinding),
          useCount: Math.max(1, row.turns ?? 1),
        }
      : {
          value: `|${rawModel}|`,
          protocol: "",
          model: rawModel,
          model_key: modelKey,
          provider,
          label: modelKey,
          lastUsedAt: now - 60_000,
          useCount: Math.max(1, row.turns ?? 1),
        }
    // Don't bump existing count on passive ledger hydration
    const exists = next.some((item) => historyIdentity(item) === historyIdentity(entry))
    if (!exists) {
      next = upsertModelHistory(next, entry, false)
    }
  }
  return next
}

export function removeModelFromHistory(history: StoredModelBinding[], target: StoredModelBinding): StoredModelBinding[] {
  const id = historyIdentity(target)
  return history.filter((item) => historyIdentity(item) !== id && item.value !== target.value)
}

function isValidStoredBinding(value: unknown): value is StoredModelBinding {
  if (!value || typeof value !== "object") return false
  const rec = value as Record<string, unknown>
  return typeof rec.model === "string" && rec.model.length > 0 && typeof rec.label === "string"
}

export function loadLastModel(storage: Pick<Storage, "getItem"> = localStorage): StoredModelBinding | undefined {
  try {
    const raw = storage.getItem(LAST_MODEL_KEY)
    if (!raw) return undefined
    const parsed: unknown = JSON.parse(raw)
    if (!isValidStoredBinding(parsed)) return undefined
    return parsed
  } catch {
    return undefined
  }
}

export function saveLastModel(
  binding: StoredModelBinding | undefined,
  storage: Pick<Storage, "setItem" | "removeItem"> = localStorage,
) {
  try {
    if (!binding) {
      storage.removeItem(LAST_MODEL_KEY)
      return
    }
    storage.setItem(LAST_MODEL_KEY, JSON.stringify(binding))
  } catch {}
}

export function loadModelHistory(storage: Pick<Storage, "getItem"> = localStorage): StoredModelBinding[] {
  try {
    const raw = storage.getItem(MODEL_HISTORY_KEY)
    if (!raw) return []
    const parsed: unknown = JSON.parse(raw)
    if (!Array.isArray(parsed)) return []
    return parsed.filter(isValidStoredBinding).sort((a, b) => b.lastUsedAt - a.lastUsedAt)
  } catch {
    return []
  }
}

export function saveModelHistory(
  history: StoredModelBinding[],
  storage: Pick<Storage, "setItem"> = localStorage,
) {
  try {
    storage.setItem(MODEL_HISTORY_KEY, JSON.stringify(history.slice(0, MAX_MODEL_HISTORY)))
  } catch {}
}

export function formatRelativeModelTime(timestampMs: number, isZh: boolean, now = Date.now()): string {
  const diffSec = Math.max(0, Math.floor((now - timestampMs) / 1000))
  if (diffSec < 60) return isZh ? "刚刚" : "Just now"
  const mins = Math.floor(diffSec / 60)
  if (mins < 60) return isZh ? `${mins} 分钟前` : `${mins}m ago`
  const hours = Math.floor(mins / 60)
  if (hours < 24) return isZh ? `${hours} 小时前` : `${hours}h ago`
  const days = Math.floor(hours / 24)
  if (days < 30) return isZh ? `${days} 天前` : `${days}d ago`
  return new Date(timestampMs).toLocaleDateString(isZh ? "zh-CN" : "en-US", { month: "short", day: "numeric" })
}

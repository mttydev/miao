import type { EngineModelRow, EngineProviderCatalogRow } from "@miao/app"
import { splitProviderAndModel, type StoredModelBinding } from "./model-store"

export type ProviderPreset = {
  id: string
  name: string
  keyPlaceholder: string
  supportsOAuth?: boolean
  defaultApiType?: "openai" | "anthropic"
  defaultBaseUrl?: string
  hintZh: string
  hintEn: string
}

export const POPULAR_PROVIDER_PRESETS: ProviderPreset[] = [
  {
    id: "openai",
    name: "OpenAI",
    keyPlaceholder: "sk-...",
    supportsOAuth: true,
    defaultApiType: "openai",
    hintZh: "支持 ChatGPT OAuth 或 API Key",
    hintEn: "ChatGPT OAuth or API key",
  },
  {
    id: "anthropic",
    name: "Anthropic",
    keyPlaceholder: "sk-ant-...",
    defaultApiType: "anthropic",
    hintZh: "Claude 系列官方 API",
    hintEn: "Official Claude API",
  },
  {
    id: "github-copilot",
    name: "GitHub Copilot",
    keyPlaceholder: "ghu_...",
    supportsOAuth: true,
    defaultApiType: "openai",
    hintZh: "支持 GitHub 设备码 OAuth 登录",
    hintEn: "Sign in via GitHub Device OAuth",
  },
  {
    id: "deepseek",
    name: "DeepSeek",
    keyPlaceholder: "sk-...",
    defaultApiType: "openai",
    hintZh: "DeepSeek 官方推理与对话模型",
    hintEn: "DeepSeek official API",
  },
  {
    id: "volcengine",
    name: "Volcengine (火山方舟)",
    keyPlaceholder: "ark-...",
    defaultApiType: "openai",
    hintZh: "火山引擎 Ark / 豆包 / DeepSeek",
    hintEn: "Volcengine Ark endpoints",
  },
  {
    id: "google",
    name: "Google Gemini",
    keyPlaceholder: "AIza...",
    defaultApiType: "openai",
    hintZh: "Gemini 系列模型 API",
    hintEn: "Google AI Studio / Gemini API",
  },
  {
    id: "openrouter",
    name: "OpenRouter",
    keyPlaceholder: "sk-or-...",
    defaultApiType: "openai",
    hintZh: "聚合多家主流大模型路由",
    hintEn: "Unified multi-provider gateway",
  },
  {
    id: "moonshot",
    name: "Moonshot (Kimi)",
    keyPlaceholder: "sk-...",
    defaultApiType: "openai",
    hintZh: "月之暗面 Kimi API",
    hintEn: "Moonshot AI / Kimi API",
  },
  {
    id: "siliconflow",
    name: "SiliconFlow (硅基流动)",
    keyPlaceholder: "sk-...",
    defaultApiType: "openai",
    hintZh: "国产高速开源模型托管",
    hintEn: "Open-weights inference platform",
  },
  {
    id: "xai",
    name: "xAI (Grok)",
    keyPlaceholder: "xai-...",
    defaultApiType: "openai",
    hintZh: "Grok 系列模型",
    hintEn: "xAI Grok models",
  },
]

export function normalizeSearchText(value: string): string {
  return value.toLowerCase().replace(/[\s/_.:-]+/g, " ").trim()
}

/**
 * Multi-token search matcher: every space-separated token in `query` must match
 * either the raw lowercase string or the punctuation-normalized form, so
 * queries like "claude 4", "gpt 5", or "deepseek v4" match reliably.
 */
export function matchesSearchTokens(haystack: string, query: string): boolean {
  const trimmed = query.trim().toLowerCase()
  if (!trimmed) return true
  const rawHay = haystack.toLowerCase()
  const normHay = normalizeSearchText(haystack)
  const tokens = trimmed.split(/\s+/).filter(Boolean)
  return tokens.every((token) => rawHay.includes(token) || normHay.includes(normalizeSearchText(token)))
}

export function extractRowProvider(row: EngineModelRow): string {
  const parsed = splitProviderAndModel(String(row.model_key ?? row.route_id ?? row.model ?? ""))
  if (parsed.provider) return parsed.provider
  if (typeof row.account === "string" && row.account.trim()) return row.account.trim()
  return "default"
}

export function deduplicateCatalogModels(models: EngineModelRow[]): EngineModelRow[] {
  const byKey = new Map<string, EngineModelRow>()
  for (const row of models) {
    const key = String(row.model_key ?? row.model ?? "")
    if (!key) continue
    const existing = byKey.get(key)
    if (!existing || (!existing.route_id && row.route_id)) {
      byKey.set(key, row)
    }
  }
  return Array.from(byKey.values())
}

export function listCatalogProviders(models: EngineModelRow[]): Array<{ id: string; count: number }> {
  const counts = new Map<string, number>()
  for (const row of deduplicateCatalogModels(models)) {
    const provider = extractRowProvider(row)
    counts.set(provider, (counts.get(provider) ?? 0) + 1)
  }
  return Array.from(counts.entries())
    .map(([id, count]) => ({ id, count }))
    .sort((a, b) => b.count - a.count || a.id.localeCompare(b.id))
}

export function filterCatalogModels(
  models: EngineModelRow[],
  query: string,
  providerFilter?: string,
): EngineModelRow[] {
  const deduped = deduplicateCatalogModels(models)
  return deduped.filter((row) => {
    const provider = extractRowProvider(row)
    if (providerFilter && providerFilter !== "all" && provider !== providerFilter) return false
    const hay = [
      String(row.model_key ?? ""),
      String(row.model ?? ""),
      String(row.route_id ?? ""),
      String(row.protocol ?? ""),
      provider,
    ].join(" ")
    return matchesSearchTokens(hay, query)
  })
}

export function filterHistoryModels(
  history: StoredModelBinding[],
  query: string,
  providerFilter?: string,
): StoredModelBinding[] {
  return history.filter((entry) => {
    const provider = entry.provider ?? splitProviderAndModel(entry.label).provider ?? "default"
    if (providerFilter && providerFilter !== "all" && provider !== providerFilter) return false
    const hay = `${entry.label} ${entry.model} ${provider} ${entry.protocol}`
    return matchesSearchTokens(hay, query)
  })
}

export function filterProviderDirectory(
  catalog: EngineProviderCatalogRow[],
  query: string,
): Array<EngineProviderCatalogRow & { preset?: ProviderPreset }> {
  const byId = new Map<string, EngineProviderCatalogRow & { preset?: ProviderPreset }>()
  for (const preset of POPULAR_PROVIDER_PRESETS) {
    byId.set(preset.id, {
      id: preset.id,
      name: preset.name,
      models: 0,
      configured: false,
      accounts: 0,
      preset,
    })
  }
  for (const row of catalog) {
    const existing = byId.get(row.id)
    byId.set(row.id, {
      ...row,
      name: existing?.preset?.name ?? row.name ?? row.id,
      preset: existing?.preset,
    })
  }
  const presetOrder = new Map(POPULAR_PROVIDER_PRESETS.map((p, i) => [p.id, i]))
  const all = Array.from(byId.values()).sort((a, b) => {
    if (a.configured !== b.configured) return a.configured ? -1 : 1
    const pa = presetOrder.get(a.id) ?? 999
    const pb = presetOrder.get(b.id) ?? 999
    if (pa !== pb) return pa - pb
    if (a.models !== b.models) return b.models - a.models
    return a.name.localeCompare(b.name)
  })
  if (!query.trim()) return all
  return all.filter((item) => {
    const hay = `${item.id} ${item.name} ${item.preset?.hintZh ?? ""} ${item.preset?.hintEn ?? ""}`
    return matchesSearchTokens(hay, query)
  })
}

export function parseCustomModelIds(raw: string): string[] {
  const seen = new Set<string>()
  const out: string[] = []
  for (const part of raw.split(/[\n,;]+/)) {
    const clean = part.trim()
    if (!clean || seen.has(clean)) continue
    seen.add(clean)
    out.push(clean)
  }
  return out
}

import { describe, expect, test } from "bun:test"
import type { EngineModelRow, EngineProviderCatalogRow } from "@miao/app"
import {
  extractRowProvider,
  filterCatalogModels,
  filterHistoryModels,
  filterProviderDirectory,
  listCatalogProviders,
  matchesSearchTokens,
  parseCustomModelIds,
} from "./model-search"
import type { StoredModelBinding } from "./model-store"

const SAMPLE_MODELS: EngineModelRow[] = [
  { model_key: "anthropic/claude-sonnet-4-5", model: "claude-sonnet-4-5", protocol: "anthropic", route_id: "r1" },
  { model_key: "openai/gpt-5.3-codex", model: "gpt-5.3-codex", protocol: "openai", route_id: "r2" },
  { model_key: "volcengine/deepseek-v4-1-flash", model: "deepseek-v4-1-flash", protocol: "openai", route_id: "r3" },
  { model_key: "openai/gpt-5.3-codex", model: "gpt-5.3-codex", protocol: "openai" },
]

const SAMPLE_HISTORY: StoredModelBinding[] = [
  {
    value: "openai::gpt-5.3-codex::r2",
    model: "gpt-5.3-codex",
    label: "openai/gpt-5.3-codex",
    provider: "openai",
    protocol: "openai",
    lastUsedAt: 1000,
    useCount: 5,
  },
  {
    value: "anthropic::claude-sonnet-4-5::r1",
    model: "claude-sonnet-4-5",
    label: "anthropic/claude-sonnet-4-5",
    provider: "anthropic",
    protocol: "anthropic",
    lastUsedAt: 900,
    useCount: 2,
  },
]

describe("model-search", () => {
  test("matches multi-token queries across punctuation and separators", () => {
    expect(matchesSearchTokens("anthropic/claude-sonnet-4-5", "claude 4 5")).toBe(true)
    expect(matchesSearchTokens("volcengine/deepseek-v4-1-flash", "volc deepseek flash")).toBe(true)
    expect(matchesSearchTokens("openai/gpt-5.3-codex", "gpt codex")).toBe(true)
    expect(matchesSearchTokens("openai/gpt-5.3-codex", "claude codex")).toBe(false)
  })

  test("deduplicates and filters catalog models by query and provider", () => {
    expect(filterCatalogModels(SAMPLE_MODELS, "").length).toBe(3)
    expect(filterCatalogModels(SAMPLE_MODELS, "codex").length).toBe(1)
    expect(filterCatalogModels(SAMPLE_MODELS, "", "volcengine").map((r) => r.model)).toEqual(["deepseek-v4-1-flash"])
    expect(extractRowProvider(SAMPLE_MODELS[0])).toBe("anthropic")
    expect(listCatalogProviders(SAMPLE_MODELS).map((p) => p.id)).toEqual(["anthropic", "openai", "volcengine"])
  })

  test("filters history models by provider and multi-token search", () => {
    expect(filterHistoryModels(SAMPLE_HISTORY, "sonnet 4").length).toBe(1)
    expect(filterHistoryModels(SAMPLE_HISTORY, "", "openai").map((h) => h.model)).toEqual(["gpt-5.3-codex"])
  })

  test("merges popular presets with engine provider catalog and filters by search", () => {
    const engineCatalog: EngineProviderCatalogRow[] = [
      { id: "volcengine", name: "Volcengine", models: 8, configured: true, accounts: 1 },
      { id: "groq", name: "Groq", models: 12, configured: false, accounts: 0 },
    ]
    const all = filterProviderDirectory(engineCatalog, "")
    expect(all[0].id).toBe("volcengine")
    expect(all[0].configured).toBe(true)
    expect(filterProviderDirectory(engineCatalog, "groq").map((p) => p.id)).toEqual(["groq"])
    expect(filterProviderDirectory(engineCatalog, "火山").map((p) => p.id)).toEqual(["volcengine"])
  })

  test("parses comma/newline/semicolon separated custom model IDs", () => {
    expect(parseCustomModelIds("gpt-5, claude-sonnet-4\ndeepseek-chat; gpt-5 , ")).toEqual([
      "gpt-5",
      "claude-sonnet-4",
      "deepseek-chat",
    ])
  })
})

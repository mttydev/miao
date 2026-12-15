import { describe, expect, test } from "bun:test"
import type { EngineModelRow } from "@miao/app"
import {
  bindingFromCatalogRow,
  loadLastModel,
  loadModelHistory,
  mergeHistoryFromHourlyModels,
  removeModelFromHistory,
  resolveCatalogMatch,
  saveLastModel,
  saveModelHistory,
  upsertModelHistory,
} from "./model-store"

function memoryStorage() {
  const map = new Map<string, string>()
  return {
    getItem: (key: string) => map.get(key) ?? null,
    setItem: (key: string, value: string) => {
      map.set(key, value)
    },
    removeItem: (key: string) => {
      map.delete(key)
    },
  }
}

describe("model-store", () => {
  const catalog: EngineModelRow[] = [
    { protocol: "openai-chat", model: "deepseek-v4-1-flash", model_key: "volcengine/deepseek-v4-1-flash", route_id: "r1" },
    { protocol: "anthropic", model: "claude-sonnet-4-5", model_key: "anthropic/claude-sonnet-4-5", route_id: "r2" },
  ]

  test("persists and reloads last selected model and history", () => {
    const storage = memoryStorage()
    const first = bindingFromCatalogRow(catalog[0], 1000)!
    const second = bindingFromCatalogRow(catalog[1], 2000)!

    saveLastModel(first, storage)
    expect(loadLastModel(storage)?.model).toBe("deepseek-v4-1-flash")

    let history = upsertModelHistory([], first)
    history = upsertModelHistory(history, second)
    history = upsertModelHistory(history, { ...first, lastUsedAt: 3000 })
    saveModelHistory(history, storage)

    const loaded = loadModelHistory(storage)
    expect(loaded.length).toBe(2)
    expect(loaded[0].model).toBe("deepseek-v4-1-flash")
    expect(loaded[0].useCount).toBe(2)
    expect(loaded[1].model).toBe("claude-sonnet-4-5")

    const afterRemove = removeModelFromHistory(loaded, loaded[0])
    expect(afterRemove.map((m) => m.model)).toEqual(["claude-sonnet-4-5"])
  })

  test("resolves stored model against refreshed catalog and merges hourly models", () => {
    const stored = bindingFromCatalogRow(catalog[0], 1000)!
    const refreshedCatalog: EngineModelRow[] = [
      { protocol: "openai-chat", model: "deepseek-v4-1-flash", model_key: "volcengine/deepseek-v4-1-flash", route_id: "r99" },
    ]
    const matched = resolveCatalogMatch(stored, refreshedCatalog)
    expect(matched?.route_id).toBe("r99")

    const merged = mergeHistoryFromHourlyModels(
      [stored],
      [
        { provider: "volcengine", model: "deepseek-v4-1-flash", turns: 5 },
        { provider: "commandcode", model: "MiniMax-M2.7", turns: 3 },
      ],
      refreshedCatalog,
      5000,
    )
    expect(merged.length).toBe(2)
    expect(merged[0].model).toBe("deepseek-v4-1-flash")
    expect(merged[0].useCount).toBe(1)
    expect(merged[1].model_key).toBe("commandcode/MiniMax-M2.7")
    expect(merged[1].useCount).toBe(3)
  })
})

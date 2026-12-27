import { describe, expect, test } from "bun:test"
import {
  CLOSE_BEHAVIOR_STORAGE_KEY,
  isMacPlatform,
  readCloseBehavior,
  recommendedCloseAction,
  resolveCloseDecision,
  writeCloseBehavior,
} from "./close-behavior"

function createMemoryStorage() {
  const map = new Map<string, string>()
  return {
    getItem: (key: string) => map.get(key) ?? null,
    setItem: (key: string, value: string) => {
      map.set(key, value)
    },
  }
}

describe("close-behavior", () => {
  test("defaults to ask on first close and persists chosen action", () => {
    const store = createMemoryStorage()
    expect(readCloseBehavior(store)).toBe("ask")
    expect(resolveCloseDecision(readCloseBehavior(store))).toBe("prompt")

    writeCloseBehavior("minimize", store)
    expect(store.getItem(CLOSE_BEHAVIOR_STORAGE_KEY)).toBe("minimize")
    expect(readCloseBehavior(store)).toBe("minimize")
    expect(resolveCloseDecision(readCloseBehavior(store))).toBe("minimize")

    writeCloseBehavior("quit", store)
    expect(readCloseBehavior(store)).toBe("quit")
    expect(resolveCloseDecision(readCloseBehavior(store))).toBe("quit")
  })

  test("falls back to ask on corrupted storage values", () => {
    const store = createMemoryStorage()
    store.setItem(CLOSE_BEHAVIOR_STORAGE_KEY, "invalid")
    expect(readCloseBehavior(store)).toBe("ask")
  })

  test("recommends minimize on macOS", () => {
    expect(isMacPlatform("macos")).toBe(true)
    expect(isMacPlatform("darwin")).toBe(true)
    expect(isMacPlatform("windows")).toBe(false)
    expect(recommendedCloseAction("macos")).toBe("minimize")
    expect(recommendedCloseAction("windows")).toBe("quit")
  })
})

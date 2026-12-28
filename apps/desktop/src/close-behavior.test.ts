import { describe, expect, test } from "bun:test"
import {
  CLOSE_BEHAVIOR_STORAGE_KEY,
  isMacPlatform,
  isWindowsPlatform,
  readCloseBehavior,
  recommendedCloseAction,
  resolveCloseDecision,
  shouldHideWindowOnClose,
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

  test("recommends minimize on macOS and hides to Dock/Tray on macOS & Windows", () => {
    expect(isMacPlatform("macos")).toBe(true)
    expect(isMacPlatform("darwin")).toBe(true)
    expect(isMacPlatform("windows")).toBe(false)
    expect(isWindowsPlatform("windows")).toBe(true)
    expect(isWindowsPlatform("win32")).toBe(true)
    expect(isWindowsPlatform("linux")).toBe(false)
    expect(shouldHideWindowOnClose("macos")).toBe(true)
    expect(shouldHideWindowOnClose("windows")).toBe(true)
    expect(shouldHideWindowOnClose("linux")).toBe(false)
    expect(recommendedCloseAction("macos")).toBe("minimize")
    expect(recommendedCloseAction("windows")).toBe("quit")
  })

  test("Windows Tauri manifest enables tray-icon for minimize-to-tray", async () => {
    const cargoToml = await Bun.file(new URL("../src-tauri/Cargo.toml", import.meta.url)).text()
    expect(cargoToml).toContain('features = ["tray-icon"]')
  })

  test("Tauri default capability allows destroy, close, minimize, and hide for window close handling", async () => {
    const capPath = new URL("../src-tauri/capabilities/default.json", import.meta.url)
    const cap = (await Bun.file(capPath).json()) as { permissions?: unknown[] }
    const perms = new Set((cap.permissions ?? []).filter((entry): entry is string => typeof entry === "string"))
    expect(perms.has("core:window:allow-close")).toBe(true)
    expect(perms.has("core:window:allow-destroy")).toBe(true)
    expect(perms.has("core:window:allow-minimize")).toBe(true)
    expect(perms.has("core:window:allow-hide")).toBe(true)
  })
})

import { describe, expect, test } from "bun:test"
import {
  buildVerifyFixPrompt,
  loadWorkspaceVerifyCommand,
  saveWorkspaceVerifyCommand,
  trimVerifyOutput,
} from "./verify-loop"

describe("verify-loop", () => {
  test("persists and reloads per-workspace verify command", () => {
    const map = new Map<string, string>()
    const store = {
      getItem: (k: string) => map.get(k) ?? null,
      setItem: (k: string, v: string) => void map.set(k, v),
      removeItem: (k: string) => void map.delete(k),
    }

    expect(loadWorkspaceVerifyCommand("/repo", store)).toBe("")
    saveWorkspaceVerifyCommand("/repo", "  bun test  ", store)
    expect(loadWorkspaceVerifyCommand("/repo", store)).toBe("bun test")
    saveWorkspaceVerifyCommand("/repo", "   ", store)
    expect(loadWorkspaceVerifyCommand("/repo", store)).toBe("")
  })

  test("strips ANSI escapes and trims overly long verification logs", () => {
    const noisy = `\x1b[31mFAIL\x1b[0m ${"a".repeat(500)} END_TRACE`
    const trimmed = trimVerifyOutput(noisy, 120)
    expect(trimmed).not.toContain("\x1b[")
    expect(trimmed).toContain("FAIL")
    expect(trimmed).toContain("END_TRACE")
    expect(trimmed.length).toBeLessThanOrEqual(160)
  })

  test("formats localized self-healing fix prompt with exit code and output", () => {
    const zh = buildVerifyFixPrompt({
      command: "cargo test",
      exitCode: 101,
      output: "assertion failed: left == right",
      isZh: true,
    })
    expect(zh).toContain("cargo test")
    expect(zh).toContain("101")
    expect(zh).toContain("assertion failed")

    const en = buildVerifyFixPrompt({
      command: "pytest",
      exitCode: 1,
      output: "AssertionError: 1 != 2",
      isZh: false,
    })
    expect(en).toContain("pytest")
    expect(en).toContain("AssertionError")
  })
})

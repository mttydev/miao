import { describe, expect, test } from "bun:test"
import type { EngineSessionSummary } from "@miao/app"
import {
  initialSessionTitle,
  isEmptyDraftSession,
  isPlaceholderSessionTitle,
  resolveSessionDisplayTitle,
} from "./session-list"

const base = (overrides: Partial<EngineSessionSummary> = {}): EngineSessionSummary => ({
  id: "ses_1",
  title: "新的任务",
  updatedAt: 1700000000000,
  pinned: false,
  archived: false,
  ...overrides,
})

describe("session-list", () => {
  test("identifies placeholder titles in both Chinese and English", () => {
    expect(isPlaceholderSessionTitle("")).toBe(true)
    expect(isPlaceholderSessionTitle("  ")).toBe(true)
    expect(isPlaceholderSessionTitle("新的任务")).toBe(true)
    expect(isPlaceholderSessionTitle("New Task")).toBe(true)
    expect(isPlaceholderSessionTitle("new task")).toBe(true)
    expect(isPlaceholderSessionTitle("修复桌面端超时")).toBe(false)
  })

  test("derives initial session title from first non-empty line", () => {
    expect(initialSessionTitle("")).toBe("")
    expect(initialSessionTitle("   \n  帮我查一下   网卡日志 \n第二行")).toBe("帮我查一下 网卡日志")
    const long = "a".repeat(60)
    expect(initialSessionTitle(long)).toBe(`${"a".repeat(48)}…`)
  })

  test("prefers custom title over preview, and preview over placeholder title", () => {
    expect(resolveSessionDisplayTitle("我的标题", "预览内容", "新的任务")).toBe("我的标题")
    expect(resolveSessionDisplayTitle("新的任务", "帮我重新下载clash party", "新的任务")).toBe(
      "帮我重新下载clash party",
    )
    expect(resolveSessionDisplayTitle("", "你好", "新的任务")).toBe("你好")
    expect(resolveSessionDisplayTitle("新的任务", undefined, "新的任务")).toBe("新的任务")
  })

  test("filters empty draft sessions while preserving sessions with content, custom titles, or active runs", () => {
    expect(isEmptyDraftSession(base())).toBe(true)
    expect(isEmptyDraftSession(base({ title: "" }))).toBe(true)
    expect(isEmptyDraftSession(base({ title: "New Task" }))).toBe(true)
    expect(isEmptyDraftSession(base({ preview: "你好" }))).toBe(false)
    expect(isEmptyDraftSession(base({ title: "自定义会话" }))).toBe(false)
    expect(isEmptyDraftSession(base({ pinned: true }))).toBe(false)
    expect(isEmptyDraftSession(base({ archived: true }))).toBe(false)
    expect(isEmptyDraftSession(base({ activeRun: true }))).toBe(false)
    expect(isEmptyDraftSession(base(), "ses_1")).toBe(false)
  })
})

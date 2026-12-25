import { describe, expect, test } from "bun:test"
import type { EngineSessionSummary } from "@miao/app"
import {
  formatSessionTimestamp,
  initialSessionTitle,
  isEmptyDraftSession,
  isPlaceholderSessionTitle,
  isSessionToday,
  matchSessionToResume,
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

  test("never classifies missing timestamps as today or just now", () => {
    const now = new Date(2026, 11, 18, 10, 30, 0).getTime()
    expect(isSessionToday(0, now)).toBe(false)
    expect(isSessionToday(-1, now)).toBe(false)
    expect(formatSessionTimestamp(0, "刚刚", true, now)).toBe("")

    // Recent (< 60s) shows "刚刚", earlier today shows HH:mm, previous day shows month/day.
    expect(isSessionToday(now - 20_000, now)).toBe(true)
    expect(formatSessionTimestamp(now - 20_000, "刚刚", true, now)).toBe("刚刚")

    const earlierToday = new Date(2026, 11, 18, 8, 5, 0).getTime()
    expect(isSessionToday(earlierToday, now)).toBe(true)
    expect(formatSessionTimestamp(earlierToday, "刚刚", true, now)).toBe("08:05")

    const yesterday = new Date(2026, 11, 17, 13, 24, 0).getTime()
    expect(isSessionToday(yesterday, now)).toBe(false)
    expect(formatSessionTimestamp(yesterday, "刚刚", true, now)).toContain("17")
  })

  test("resolves a unique session to resume by exact id, id prefix, or title query", () => {
    const list = [
      base({ id: "ses_alpha123", title: "Fix OAuth login", preview: "github 429" }),
      base({ id: "ses_beta456", title: "Fix search bar", preview: "filter rows" }),
    ]
    expect(matchSessionToResume(list, "", "New Task")).toBeUndefined()
    expect(matchSessionToResume(list, "ses_alpha123", "New Task")?.id).toBe("ses_alpha123")
    expect(matchSessionToResume(list, "ses_beta", "New Task")?.id).toBe("ses_beta456")
    expect(matchSessionToResume(list, "fix oauth login", "New Task")?.id).toBe("ses_alpha123")
    expect(matchSessionToResume(list, "github 429", "New Task")?.id).toBe("ses_alpha123")
    // Ambiguous query returns undefined so the caller opens the filtered session list.
    expect(matchSessionToResume(list, "Fix", "New Task")).toBeUndefined()
    expect(matchSessionToResume(list, "ses_", "New Task")).toBeUndefined()
  })
})

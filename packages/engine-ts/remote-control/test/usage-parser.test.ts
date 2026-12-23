import { describe, expect, test } from "bun:test"
import {
  buildMiaoUsageInspection,
  extractCommandOverlay,
  formatResetAtMs,
  hasModalDismissHint,
  parseTerminalCommandOutput,
} from "../src/usage-parser"

describe("usage-parser", () => {
  test("parses Codex 5h and weekly limits into localized windows", () => {
    const raw = [
      "Model: gpt-5.4-codex",
      "5h limit:      [██████████████████░░] 97% left (resets in 39m)",
      "Weekly limit:  [██████████████░░░░░░] 74% left (resets Thu 15:38)",
    ].join("\n")

    const result = parseTerminalCommandOutput("/usage", raw, { id: "codex", label: "Codex" })
    expect(result.title).toBe("智能体使用限额")
    expect(result.subtitle).toBe("Codex")
    expect(result.windows).toEqual([
      {
        label: "5 小时使用限额",
        remainingPercent: 97,
        usedPercent: 3,
        valueText: "剩余 97%",
        resetText: "39 分钟后重置",
      },
      {
        label: "每周使用限额",
        remainingPercent: 74,
        usedPercent: 26,
        valueText: "剩余 74%",
        resetText: "重置时间：Thu 15:38",
      },
    ])
    expect(result.metrics).toEqual([{ label: "模型", value: "gpt-5.4-codex" }])
  })

  test("parses Claude Code multi-line used-percentage blocks", () => {
    const raw = [
      "Current session",
      "████░░░░░░░░░░░░ 23% used",
      "Resets 4pm (Asia/Shanghai)",
      "",
      "Current week (all models)",
      "███████░░░░░░░░░ 41% used",
      "Resets Thu 3:38pm",
    ].join("\n")

    const result = parseTerminalCommandOutput("/usage", raw, { id: "claude", label: "Claude Code" })
    expect(result.windows).toEqual([
      {
        label: "当前会话限额",
        remainingPercent: 77,
        usedPercent: 23,
        valueText: "剩余 77%",
        detail: "已用 23%",
        resetText: "重置时间：4pm (Asia/Shanghai)",
      },
      {
        label: "每周使用限额",
        remainingPercent: 59,
        usedPercent: 41,
        valueText: "剩余 59%",
        detail: "已用 41%",
        resetText: "重置时间：Thu 3:38pm",
      },
    ])
  })

  test("parses Chinese usage lines matching screenshot format", () => {
    const raw = [
      "5 小时使用限额    剩余 97%",
      "██████████████████████░",
      "39 分钟后重置",
      "每周使用限额      剩余 74%",
      "███████████████░░░░░░░░",
      "于周四 下午3:38重置",
    ].join("\n")

    const result = parseTerminalCommandOutput("/usage", raw, { id: "agy", label: "Antigravity" })
    expect(result.windows).toEqual([
      {
        label: "5 小时使用限额",
        remainingPercent: 97,
        usedPercent: 3,
        valueText: "剩余 97%",
        resetText: "39 分钟后重置",
      },
      {
        label: "每周使用限额",
        remainingPercent: 74,
        usedPercent: 26,
        valueText: "剩余 74%",
        resetText: "于周四 下午3:38重置",
      },
    ])
  })

  test("extracts boxed TUI modal overlay and detects Esc dismiss hint", () => {
    const before = ["Previous conversation line", "> "].join("\n")
    const after = [
      "Previous conversation line",
      "╭──────────────────────────────────────────╮",
      "│ Current session                          │",
      "│ ████░░░░░░░░ 20% used                    │",
      "│ Resets in 1h 15m                         │",
      "│ Esc to cancel                            │",
      "╰──────────────────────────────────────────╯",
    ].join("\n")

    expect(hasModalDismissHint(after)).toBe(true)
    const overlay = extractCommandOverlay(before, after, "/usage")
    expect(overlay).toContain("Current session")
    expect(overlay).toContain("20% used")
    expect(overlay).not.toContain("Esc to cancel")
  })

  test("extracts agy Models & Quota panel without scrolled-up chat history and parses grouped limits", () => {
    const before = [
      "1. 主机端鉴权拦截",
      "2. Windows 盘符探测与权限错误区分",
      "miao-remote 即可。",
      "> ",
    ].join("\n")
    const after = [
      "2. Windows 盘符探测与权限错误区分",
      "miao-remote 即可。",
      "",
      "└ Models & Quota",
      "",
      "Account: dingzhigang@gmail.com",
      "",
      "GEMINI MODELS",
      "Models within this group: Gemini 4 Neon, Gemini 4 Carbon, Gemini 4 Hydro",
      "",
      "Weekly Limit Remaining",
      "  [███████████████████████████████████░░░░░░░░░░░░░░░] 69.41%",
      "  Refreshes in 4d 22h 17m",
      "",
      "Five Hour Limit Remaining",
      "  [█████████████████████████████████████████████████░] 97.80%",
      "  Refreshes in 4h 23m",
      "",
      "CLAUDE AND GPT MODELS",
      "Models within this group: Claude Opus 5.5, Claude Sonnet 5.5",
      "",
      "Weekly Limit Remaining",
      "  [████████████░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░] 23.95%",
      "  Refreshes in 2d 0h 32m",
      "",
      "Five Hour Limit Remaining",
      "  [██████████████████████████████████████████████████] 100.00%",
      "  Quota available",
      "",
      "Within each group, models share a weekly limit and a 5-hour limit.",
      "(1–25 of 30 lines)",
      "",
      "esc Close",
      "                                                    Gemini 4 Neon · high",
    ].join("\n")

    expect(hasModalDismissHint(after)).toBe(true)
    const overlay = extractCommandOverlay(before, after, "/usage")
    expect(overlay).not.toContain("Windows 盘符")
    expect(overlay).not.toContain("miao-remote 即可")
    expect(overlay).not.toContain("esc Close")
    expect(overlay).not.toContain("Gemini 4 Neon · high")
    expect(overlay).not.toContain("(1–25 of 30 lines)")
    expect(overlay).toContain("Models & Quota")
    expect(overlay).toContain("Account: dingzhigang@gmail.com")

    const result = parseTerminalCommandOutput("/usage", overlay, { id: "agy", label: "Antigravity" })
    expect(result.title).toBe("智能体使用限额")
    expect(result.subtitle).toBe("Antigravity")
    expect(result.metrics).toEqual([{ label: "账号", value: "dingzhigang@gmail.com" }])
    expect(result.windows).toEqual([
      {
        label: "Gemini · 每周使用限额",
        remainingPercent: 69.4,
        usedPercent: 30.6,
        valueText: "剩余 69.4%",
        resetText: "4 天 22 小时 17 分钟后重置",
      },
      {
        label: "Gemini · 5 小时使用限额",
        remainingPercent: 97.8,
        usedPercent: 2.2,
        valueText: "剩余 97.8%",
        resetText: "4 小时 23 分钟后重置",
      },
      {
        label: "Claude & GPT · 每周使用限额",
        remainingPercent: 24,
        usedPercent: 76,
        valueText: "剩余 24%",
        resetText: "2 天 32 分钟后重置",
      },
      {
        label: "Claude & GPT · 5 小时使用限额",
        remainingPercent: 100,
        usedPercent: 0,
        valueText: "剩余 100%",
        resetText: "额度充足",
      },
    ])
  })

  test("builds structured miao inspection from quota and usage reports", () => {
    const now = Date.UTC(2026, 11, 7, 14, 0, 0)
    const quota = {
      providers: [
        {
          provider: "zhipuai-coding-plan",
          plan: "pro",
          windows: [
            {
              id: "5h",
              label: "tokens · 5 Hours",
              unit: "tokens",
              used: 300,
              limit: 10000,
              percent: 3,
              resets_at_ms: now + 39 * 60_000,
            },
            {
              id: "1w",
              label: "tokens · Weekly",
              unit: "tokens",
              used: 26000,
              limit: 100000,
              percent: 26,
              resets_at_ms: now + 3 * 24 * 3600_000,
            },
          ],
        },
      ],
    }
    const usage = {
      turns: 6,
      context: { tokens: 12500, window: 200000 },
      tokens: { input: 18000, output: 4200, cacheRead: 9500 },
      cost: { spend: [{ currency: "USD", amount: 0.14 }] },
    }
    const result = buildMiaoUsageInspection("/usage", quota, usage, { model: "glm-5" }, now)
    expect(result.title).toBe("智能体使用限额")
    expect(result.subtitle).toBe("miao · zhipuai-coding-plan (pro)")
    expect(result.windows.length).toBe(2)
    expect(result.windows[0]!.label).toBe("5 小时使用限额")
    expect(result.windows[0]!.remainingPercent).toBe(97)
    expect(result.windows[0]!.resetText).toBe("39 分钟后重置")
    expect(result.windows[1]!.label).toBe("每周使用限额")
    expect(result.windows[1]!.remainingPercent).toBe(74)
    expect(result.metrics.some((m) => m.label === "当前模型" && m.value === "glm-5")).toBe(true)
    expect(result.metrics.some((m) => m.label === "会话费用" && m.value === "$0.14")).toBe(true)
    expect(formatResetAtMs(now + 15 * 60_000, now)).toBe("15 分钟后重置")
  })

  test("parses agy usage CLI TSV output into grouped localized progress windows", () => {
    const now = Date.parse("2026-12-08T07:00:00Z")
    const raw = [
      "Gemini Models\tWeekly Limit Remaining\t64%\t2026-12-13T00:17:05Z",
      "Gemini Models\tFive Hour Limit Remaining\t98%\t2026-12-08T11:23:32Z",
      "Claude and GPT models\tWeekly Limit Remaining\t24%\t2026-12-10T02:32:08Z",
      "Claude and GPT models\tFive Hour Limit Remaining\t100%\t1970-01-01T00:00:00Z",
    ].join("\n")

    const inspection = parseTerminalCommandOutput(
      "/usage",
      raw,
      { id: "agy", label: "Antigravity" },
      now,
    )

    expect(inspection.windows.map((w) => [w.label, w.remainingPercent])).toEqual([
      ["Gemini · 每周使用限额", 64],
      ["Gemini · 5 小时使用限额", 98],
      ["Claude & GPT · 每周使用限额", 24],
      ["Claude & GPT · 5 小时使用限额", 100],
    ])
    expect(inspection.windows[1]?.resetText).toBe("4 小时 24 分钟后重置")
    expect(inspection.windows[3]?.resetText).toBe("额度充足")
  })

  test("does not treat live running 'esc to cancel' footer as a dismissible modal overlay", () => {
    const runningScreen = [
      "● Ran (tmux list-panes ...)",
      "⣻  Thinking... 4s",
      "──────────────────────────────────────────────────────────────────────────",
      ">",
      "──────────────────────────────────────────────────────────────────────────",
      "esc to cancel                    Gemini 4 Neon · high · 1 task(s) · /tasks",
    ].join("\n")

    expect(hasModalDismissHint(runningScreen)).toBe(false)

    const resumeModal = [
      "  Conversations",
      "  Type to search conversations...  (type title:<query> to filter by title)",
      "> Greeting And Hello                              5204 steps      just now",
      "Keyboard: enter Select  f2 Rename  f4 Delete  tab Switch Tab",
      "  esc Go back / Clear search",
      "                                                      Gemini 4 Neon · high",
    ].join("\n")

    expect(hasModalDismissHint(resumeModal)).toBe(true)

    const activeAgentView = [
      "◆ Agent View",
      "──────────────────────────────────────────────────────────────────────────",
      "  ◆ 测试   idle",
      "──────────────────────────────────────────────────────────────────────────",
      "? all keys · alt+[ list",
    ].join("\n")
    expect(hasModalDismissHint(activeAgentView)).toBe(true)

    const scrolledPastAgentView = [
      "? all keys · alt+[ list",
      "──────────────────────────────────────────────────────────────────────────",
      "◆ 测试",
      "手机下好后随时告诉我第二十五卷的方向。",
      "──────────────────────────────────────────────────────────────────────────",
      ">",
      "──────────────────────────────────────────────────────────────────────────",
      "? for shortcuts                                         Gemini Neon · high",
    ].join("\n")
    expect(hasModalDismissHint(scrolledPastAgentView)).toBe(false)
  })
})

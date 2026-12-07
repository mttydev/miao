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
})

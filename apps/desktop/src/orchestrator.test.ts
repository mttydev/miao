import { describe, expect, test } from "bun:test"
import { buildOrchestratorPrompt, buildSynthesizeWorkersPrompt, summarizeWorkerTree } from "./orchestrator"
import type { SubagentCardItem } from "./subagent-panel"

describe("orchestrator", () => {
  const sampleCards: SubagentCardItem[] = [
    {
      sessionId: "s1",
      title: "Backend API slice",
      agent: "coder",
      status: "idle",
      explore: false,
      background: true,
      messageCount: 6,
      totalTokens: 12_400,
      recentTools: [],
    },
    {
      sessionId: "s2",
      title: "Desktop UI slice",
      agent: "coder",
      status: "busy",
      explore: false,
      background: true,
      messageCount: 3,
      totalTokens: 8_100,
      recentTools: [],
    },
  ]

  test("summarizes worker tree counts and settled state", () => {
    const running = summarizeWorkerTree(sampleCards)
    expect(running.total).toBe(2)
    expect(running.running).toBe(1)
    expect(running.idle).toBe(1)
    expect(running.totalTokens).toBe(20_500)
    expect(running.allSettled).toBe(false)

    const settled = summarizeWorkerTree(sampleCards.map((c) => ({ ...c, status: "idle" })))
    expect(settled.allSettled).toBe(true)
  })

  test("builds clamped multi-worktree orchestrator prompts", () => {
    expect(buildOrchestratorPrompt("   ", 2, true)).toBeUndefined()
    const zh = buildOrchestratorPrompt("重构缓存诊断并补齐单测", 5, true)
    expect(zh).toContain("3 个职责互不重叠")
    expect(zh).toContain("重构缓存诊断并补齐单测")

    const en = buildOrchestratorPrompt("Add billing export", 1, false)
    expect(en).toContain("2 non-overlapping parallel worker slices")
  })

  test("builds synthesis prompt listing all worker cards", () => {
    expect(buildSynthesizeWorkersPrompt([], false)).toBeUndefined()
    const prompt = buildSynthesizeWorkersPrompt(sampleCards, false)
    expect(prompt).toContain("Backend API slice")
    expect(prompt).toContain("Desktop UI slice")
    expect(prompt).toContain("PR title")
  })
})

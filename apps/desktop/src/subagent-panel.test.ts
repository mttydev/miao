import { describe, expect, test } from "bun:test"
import { buildSubagentCards } from "./subagent-panel"

describe("subagent-panel", () => {
  test("merges EngineChildSession rows with fallback jobs and sorts busy before stalled before idle", () => {
    const cards = buildSubagentCards(
      [
        {
          session_id: "child-idle",
          title: "Schema Auditor",
          agent: "explore",
          explore: true,
          status: "idle",
          message_count: 6,
          tokens: { input: 1200, output: 300, cached: 500 },
          tools: [
            { name: "read", state: "ok" },
            { name: "grep", state: "ok" },
            { name: "glob", state: "ok" },
            { name: "list", state: "ok" },
          ],
        },
        {
          session_id: "child-busy",
          title: "Test Runner",
          agent: "build",
          background: true,
          status: "busy",
          message_count: 2,
          tokens: { input: 400, output: 100 },
        },
        {
          session_id: "child-stalled",
          title: "Legacy Migration",
          status: "busy",
          stalled: true,
          message_count: 4,
        },
      ],
      [
        { session_id: "child-busy", title: "Duplicate ignored", status: "running" },
        { session_id: "child-fallback", title: "Background Worker", status: "running" },
      ],
    )

    expect(cards.map((c) => c.sessionId)).toEqual(["child-busy", "child-fallback", "child-stalled", "child-idle"])
    const idle = cards.find((c) => c.sessionId === "child-idle")!
    expect(idle.totalTokens).toBe(2000)
    expect(idle.recentTools.map((t) => t.name)).toEqual(["grep", "glob", "list"])
    expect(idle.explore).toBe(true)
  })
})

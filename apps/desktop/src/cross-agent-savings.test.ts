import { describe, expect, test } from "bun:test"
import { buildCrossAgentSavingsSummary } from "./cross-agent-savings"

describe("cross-agent-savings", () => {
  test("computes miao KV-cache savings ratio and aggregates external agent sources", () => {
    const summary = buildCrossAgentSavingsSummary(
      {
        hours: 24,
        buckets: [],
        totals: {
          turns: 48,
          tokens: 1_250_000,
          cache_hit_ratio: 0.92,
          costs: [],
        },
        by_provider: [],
        by_model: [],
      },
      {
        config: { enabled: ["claude", "codex"], auto_sync_on_startup: true, sync_memories: true },
        sources: [
          {
            id: "claude",
            label: "Claude Code",
            description: "Anthropic CLI",
            detected: true,
            enabled: true,
            session_count: 14,
            synced_count: 12,
            rule_count: 2,
            base_path: "~/.claude",
          },
          {
            id: "codex",
            label: "Codex CLI",
            description: "OpenAI CLI",
            detected: true,
            enabled: true,
            session_count: 8,
            synced_count: 8,
            rule_count: 1,
            base_path: "~/.codex",
          },
          {
            id: "cursor",
            label: "Cursor",
            description: "Cursor IDE",
            detected: false,
            enabled: false,
            session_count: 0,
            synced_count: 0,
            rule_count: 0,
            base_path: "~/.cursor",
          },
        ],
      },
    )

    expect(summary.miaoTurns).toBe(48)
    expect(summary.miaoTotalTokens).toBe(1_250_000)
    expect(summary.cacheHitRatio).toBe(0.92)
    expect(summary.estimatedInputSavingsPct).toBe(78)
    expect(summary.externalDetectedCount).toBe(2)
    expect(summary.externalTotalSessions).toBe(22)
    expect(summary.externalSyncedSessions).toBe(20)
    expect(summary.externalSources).toHaveLength(3)
  })

  test("falls back cleanly when hourly usage and external sync are absent", () => {
    const summary = buildCrossAgentSavingsSummary(undefined, undefined, 0.8)
    expect(summary.miaoTurns).toBe(0)
    expect(summary.cacheHitRatio).toBe(0.8)
    expect(summary.estimatedInputSavingsPct).toBe(68)
    expect(summary.externalDetectedCount).toBe(0)
  })
})

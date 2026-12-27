import { describe, expect, test } from "bun:test"
import { analyzeContextCompiler, translateCacheCause } from "./context-compiler"

describe("context-compiler", () => {
  test("classifies optimal cache hit with stable prefix dominance", () => {
    const report = analyzeContextCompiler(
      {
        cacheDiagnostics: {
          hitRatio: 0.94,
          warmTurns: 18,
          expectedRebuilds: 1,
          misses: { turns: 1, tokens: 4200, byCause: { first_turn: 1, none: 18 } },
          gaps: { coldMedianMinutes: 14, readMedianMinutes: 1.5 },
          recommendations: [],
        },
      },
      {
        tokens: 42_000,
        window: 200_000,
        cacheHitRatio: 0.94,
        parts: [
          { kind: "system", tokens: 7_000 },
          { kind: "tools", tokens: 12_000 },
          { kind: "assistant", tokens: 15_000 },
          { kind: "user", tokens: 2_000 },
          { kind: "tool", tokens: 6_000 },
        ],
      },
      true,
    )

    expect(report.grade).toBe("optimal")
    expect(report.stableTokens).toBe(36_000)
    expect(report.volatileTokens).toBe(6_000)
    expect(report.stablePct).toBe(86)
    expect(report.volatilePct).toBe(14)
    expect(report.toolBloatWarning).toBe(false)
    expect(report.missCauses).toHaveLength(1)
    expect(report.missCauses[0].label).toBe("首轮冷启动")
  })

  test("flags volatile tool bloat and translates invalidation causes", () => {
    const report = analyzeContextCompiler(
      {
        cacheDiagnostics: {
          hitRatio: 0.52,
          warmTurns: 2,
          expectedRebuilds: 3,
          lastInvalidation: { cause: "tools_changed", at_ms: 1700000000000 },
          misses: { turns: 4, tokens: 25_000, byCause: { ttl_expired: 3, tools_changed: 1 } },
          recommendations: ["Keep tool definitions stable between turns."],
        },
      },
      {
        tokens: 30_000,
        window: 128_000,
        parts: [
          { kind: "system", tokens: 6_000 },
          { kind: "assistant", tokens: 6_000 },
          { kind: "tool", tokens: 18_000 },
        ],
      },
      false,
    )

    expect(report.grade).toBe("degraded")
    expect(report.toolBloatWarning).toBe(true)
    expect(report.volatilePct).toBe(60)
    expect(report.lastInvalidation?.label).toBe("Tool schema changed")
    expect(report.missCauses[0].cause).toBe("ttl_expired")
    expect(report.recommendations[0]).toContain("60%")
    expect(translateCacheCause("model_changed", true)).toBe("切换模型")
  })
})

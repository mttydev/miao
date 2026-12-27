import { describe, expect, test } from "bun:test"
import type { EngineRaceCandidateStatus, EngineRaceVerifyResult } from "@miao/app"
import { defaultRaceCandidates, extraThirdRaceCandidate, rankRaceCandidates, recommendedRaceWinnerId } from "./branch-race"

function makeStatus(overrides: Partial<EngineRaceCandidateStatus>): EngineRaceCandidateStatus {
  return {
    session_id: "ses_a",
    worktree_path: "/tmp/a",
    state: "idle",
    turns: 3,
    input_tokens: 10_000,
    output_tokens: 800,
    cache_read_tokens: 9_000,
    cache_hit_ratio: 0.9,
    cost_amount: 0.02,
    currency: "USD",
    changed_files: ["src/app.ts"],
    additions: 24,
    deletions: 6,
    diff_preview: "src/app.ts | 30 +++---",
    last_message: "Done",
    ...overrides,
  }
}

describe("branch-race", () => {
  test("provides localized default 2-branch and optional 3rd-branch presets", () => {
    const zh = defaultRaceCandidates(true)
    expect(zh).toHaveLength(2)
    expect(zh[0].label).toContain("方案 A")
    expect(extraThirdRaceCandidate(false).label).toContain("Branch C")
  })

  test("ranks verified passing branch above failing or unverified branches", () => {
    const a = makeStatus({ session_id: "ses_a", additions: 200, deletions: 80 })
    const b = makeStatus({ session_id: "ses_b", additions: 20, deletions: 5 })
    const verifications: Record<string, EngineRaceVerifyResult> = {
      ses_a: { worktree_path: "/tmp/a", command: "bun test", ok: true, exit_code: 0, duration_ms: 900, output: "ok" },
      ses_b: { worktree_path: "/tmp/b", command: "bun test", ok: false, exit_code: 1, duration_ms: 800, output: "fail" },
    }
    const ranked = rankRaceCandidates([a, b], verifications)
    expect(ranked[0].sessionId).toBe("ses_a")
    expect(recommendedRaceWinnerId([a, b], verifications)).toBe("ses_a")
  })

  test("prefers focused diff and higher cache hit when both pass verification", () => {
    const focused = makeStatus({ session_id: "ses_focused", additions: 15, deletions: 4, cache_hit_ratio: 0.96, cost_amount: 0.01 })
    const sprawling = makeStatus({ session_id: "ses_big", additions: 800, deletions: 200, cache_hit_ratio: 0.5, cost_amount: 0.15 })
    const verifications: Record<string, EngineRaceVerifyResult> = {
      ses_focused: { worktree_path: "/tmp/a", command: "bun test", ok: true, exit_code: 0, duration_ms: 500, output: "ok" },
      ses_big: { worktree_path: "/tmp/b", command: "bun test", ok: true, exit_code: 0, duration_ms: 500, output: "ok" },
    }
    expect(recommendedRaceWinnerId([sprawling, focused], verifications)).toBe("ses_focused")
  })
})

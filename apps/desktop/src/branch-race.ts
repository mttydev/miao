import type { EngineRaceCandidateStatus, EngineRaceVerifyResult } from "@miao/app"

export type RaceDraftCandidate = {
  id: string
  label: string
  strategyHint: string
  modelKey: string
}

export function defaultRaceCandidates(isZh: boolean): RaceDraftCandidate[] {
  return [
    {
      id: "cand_a",
      label: isZh ? "方案 A · 最小改动" : "Branch A · Minimal",
      strategyHint: isZh
        ? "采用最小、最稳妥的外科手术式修改，严格控制 diff 范围并避免无关重构。"
        : "Take the smallest, safest surgical diff with minimal blast radius and zero unrelated refactors.",
      modelKey: "",
    },
    {
      id: "cand_b",
      label: isZh ? "方案 B · 根因重构" : "Branch B · Clean Refactor",
      strategyHint: isZh
        ? "从根因出发设计更干净的结构实现，并补齐关键边界条件与单元测试。"
        : "Fix the underlying root cause cleanly with strong invariants and thorough edge-case unit tests.",
      modelKey: "",
    },
  ]
}

export function extraThirdRaceCandidate(isZh: boolean): RaceDraftCandidate {
  return {
    id: "cand_c",
    label: isZh ? "方案 C · 性能优先" : "Branch C · Performance",
    strategyHint: isZh
      ? "优先考虑执行性能、低内存占用与并发安全，必要时提供基准验证。"
      : "Optimize for latency, memory efficiency, and concurrency safety while keeping code readable.",
    modelKey: "",
  }
}

export type RaceScore = {
  sessionId: string
  score: number
  reasons: string[]
}

/**
 * Rank competing speculative branches once they have diff/verification results.
 * Priority: verified pass (+1000) > idle with real edits (+100) > clean diff size > cache hit & lower cost.
 */
export function rankRaceCandidates(
  statuses: EngineRaceCandidateStatus[],
  verifications: Record<string, EngineRaceVerifyResult | undefined>,
): RaceScore[] {
  const scored = statuses.map((status) => {
    let score = 0
    const reasons: string[] = []
    const verify = verifications[status.session_id]

    if (verify) {
      if (verify.ok) {
        score += 1000
        reasons.push("verify_pass")
      } else {
        score -= 400
        reasons.push("verify_fail")
      }
    }

    if (status.state === "idle") {
      score += 100
    } else if (status.state === "running") {
      score -= 50
    }

    if (status.changed_files.length > 0) {
      score += 80
      // Prefer concise, focused changes over sprawling diffs when verification is tied.
      const churn = status.additions + status.deletions
      score -= Math.min(60, Math.floor(churn / 40))
    }

    if (typeof status.cache_hit_ratio === "number" && status.cache_hit_ratio >= 0.7) {
      score += Math.round(status.cache_hit_ratio * 20)
      reasons.push("high_cache_hit")
    }

    if (status.cost_amount > 0) {
      score -= Math.min(30, Math.round(status.cost_amount * 100))
    }

    return { sessionId: status.session_id, score, reasons }
  })

  return scored.sort((a, b) => b.score - a.score)
}

export function recommendedRaceWinnerId(
  statuses: EngineRaceCandidateStatus[],
  verifications: Record<string, EngineRaceVerifyResult | undefined>,
): string | undefined {
  if (statuses.length < 2) return undefined
  const anyIdle = statuses.some((s) => s.state === "idle" && s.changed_files.length > 0)
  if (!anyIdle) return undefined
  const ranked = rankRaceCandidates(statuses, verifications)
  const top = ranked[0]
  const second = ranked[1]
  if (!top || top.score <= 0) return undefined
  if (second && top.score === second.score) return undefined
  return top.sessionId
}

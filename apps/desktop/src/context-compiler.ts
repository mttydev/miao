import type { SessionContextUsage } from "./events"

export type ContextCompilerGrade = "optimal" | "healthy" | "degraded" | "cold"

export type ContextCompilerCause = {
  cause: string
  label: string
  count: number
}

export type ContextCompilerReport = {
  grade: ContextCompilerGrade
  hitRatio?: number
  stableTokens: number
  volatileTokens: number
  totalPartTokens: number
  stablePct: number
  volatilePct: number
  toolBloatWarning: boolean
  warmTurns: number
  expectedRebuilds: number
  missTurns: number
  missTokens: number
  missCauses: ContextCompilerCause[]
  lastInvalidation?: { cause: string; label: string; atMs?: number }
  coldMedianMinutes?: number
  readMedianMinutes?: number
  recommendations: string[]
  hasDiagnostics: boolean
}

const CAUSE_LABELS_ZH: Record<string, string> = {
  system_changed: "系统提示词变更",
  system_prompt_changed: "系统提示词变更",
  tools_changed: "工具定义变更",
  tool_schema_changed: "工具定义变更",
  model_changed: "切换模型",
  route_changed: "切换路由/节点",
  ttl_expired: "服务端缓存 TTL 过期",
  idle_gap: "空闲超时导致缓存失效",
  compaction: "上下文压缩重建",
  history_edited: "历史前缀发生改写",
  prefix_changed: "前缀指纹变化",
  first_turn: "首轮冷启动",
  cold_start: "首轮冷启动",
  unknown: "未知/服务端驱逐",
}

const CAUSE_LABELS_EN: Record<string, string> = {
  system_changed: "System prompt changed",
  system_prompt_changed: "System prompt changed",
  tools_changed: "Tool schema changed",
  tool_schema_changed: "Tool schema changed",
  model_changed: "Model switched",
  route_changed: "Route switched",
  ttl_expired: "Provider KV-cache TTL expired",
  idle_gap: "Idle gap evicted warm cache",
  compaction: "Context compacted",
  history_edited: "History prefix mutated",
  prefix_changed: "Prefix fingerprint changed",
  first_turn: "Initial cold turn",
  cold_start: "Initial cold turn",
  unknown: "Server-side cache eviction",
}

export function translateCacheCause(raw: string, isZh: boolean): string {
  const key = raw.trim().toLowerCase()
  const dict = isZh ? CAUSE_LABELS_ZH : CAUSE_LABELS_EN
  return dict[key] ?? raw.replaceAll("_", " ")
}

function asNumber(val: unknown): number | undefined {
  return typeof val === "number" && Number.isFinite(val) ? val : undefined
}

export function analyzeContextCompiler(
  usage: Record<string, unknown> | undefined,
  contextUsage: SessionContextUsage | undefined,
  isZh: boolean,
): ContextCompilerReport {
  const parts = contextUsage?.parts ?? []
  let stableTokens = 0
  let volatileTokens = 0
  for (const part of parts) {
    if (part.kind === "tool" || part.kind === "other") {
      volatileTokens += Math.max(0, part.tokens)
    } else {
      stableTokens += Math.max(0, part.tokens)
    }
  }
  const totalPartTokens = stableTokens + volatileTokens
  const stablePct = totalPartTokens > 0 ? Math.round((stableTokens / totalPartTokens) * 100) : 0
  const volatilePct = totalPartTokens > 0 ? Math.max(0, 100 - stablePct) : 0
  const toolBloatWarning = volatilePct >= 40 && totalPartTokens >= 8_000

  const diag = (usage?.cacheDiagnostics ?? {}) as Record<string, unknown>
  const hitRatio = asNumber(diag.hitRatio) ?? contextUsage?.cacheHitRatio
  const warmTurns = asNumber(diag.warmTurns) ?? 0
  const expectedRebuilds = asNumber(diag.expectedRebuilds) ?? 0

  const misses = (diag.misses ?? {}) as Record<string, unknown>
  const missTurns = asNumber(misses.turns) ?? 0
  const missTokens = asNumber(misses.tokens) ?? 0

  const missCauses: ContextCompilerCause[] = []
  const byCause = misses.byCause
  if (byCause && typeof byCause === "object" && !Array.isArray(byCause)) {
    for (const [cause, rawCount] of Object.entries(byCause as Record<string, unknown>)) {
      if (cause === "none") continue
      const count = asNumber(rawCount) ?? 0
      if (count > 0) {
        missCauses.push({ cause, label: translateCacheCause(cause, isZh), count })
      }
    }
  }
  missCauses.sort((a, b) => b.count - a.count)

  const rawLastInv = diag.lastInvalidation as Record<string, unknown> | null | undefined
  const lastInvalidation =
    rawLastInv && typeof rawLastInv.cause === "string" && rawLastInv.cause !== "none"
      ? {
          cause: rawLastInv.cause,
          label: translateCacheCause(rawLastInv.cause, isZh),
          atMs: asNumber(rawLastInv.at_ms),
        }
      : undefined

  const gaps = (diag.gaps ?? {}) as Record<string, unknown>
  const coldMedianMinutes = asNumber(gaps.coldMedianMinutes)
  const readMedianMinutes = asNumber(gaps.readMedianMinutes)

  const recommendations: string[] = []
  if (Array.isArray(diag.recommendations)) {
    for (const item of diag.recommendations) {
      if (typeof item === "string" && item.trim()) {
        recommendations.push(item.trim())
      }
    }
  }
  if (toolBloatWarning) {
    recommendations.unshift(
      isZh
        ? `工具输出占上下文 ${volatilePct}%，建议执行一次上下文裁剪以压缩尾部噪音并保持稳定前缀缓存命中。`
        : `Tool outputs account for ${volatilePct}% of the window; compacting now trims volatile tail noise while preserving cache efficiency.`,
    )
  }

  let grade: ContextCompilerGrade = "cold"
  if (hitRatio !== undefined) {
    if (hitRatio >= 0.85 && !toolBloatWarning) {
      grade = "optimal"
    } else if (hitRatio >= 0.6 && !toolBloatWarning) {
      grade = "healthy"
    } else {
      grade = "degraded"
    }
  } else if (toolBloatWarning) {
    grade = "degraded"
  }

  const hasDiagnostics =
    totalPartTokens > 0 ||
    hitRatio !== undefined ||
    warmTurns > 0 ||
    missTurns > 0 ||
    missCauses.length > 0 ||
    recommendations.length > 0

  return {
    grade,
    hitRatio,
    stableTokens,
    volatileTokens,
    totalPartTokens,
    stablePct,
    volatilePct,
    toolBloatWarning,
    warmTurns,
    expectedRebuilds,
    missTurns,
    missTokens,
    missCauses,
    lastInvalidation,
    coldMedianMinutes,
    readMedianMinutes,
    recommendations: recommendations.slice(0, 4),
    hasDiagnostics,
  }
}

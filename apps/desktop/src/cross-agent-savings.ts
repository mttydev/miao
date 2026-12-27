/**
 * Unified Cross-Agent Usage & miao Savings Comparison (Sprint 3).
 *
 * Combines `miao-engine` 24h KV-cache / token telemetry with opt-in `external_sync`
 * source discovery (Claude Code, Codex, Gemini/Antigravity, DeepSeek Harness, Cursor)
 * so operators can compare miao's context-compiler savings directly against uncached
 * baseline turns and external agent activity.
 */

import type { EngineExternalSyncStatus, EngineHourlyUsage } from "@miao/app"

export type ExternalAgentBreakdownRow = {
  id: string
  label: string
  detected: boolean
  enabled: boolean
  sessionCount: number
  syncedCount: number
}

export type CrossAgentSavingsSummary = {
  miaoTurns: number
  miaoTotalTokens: number
  cacheHitRatio: number | undefined
  /** Estimated percentage of input token spend avoided thanks to KV-cache reuse (assuming ~90% cached discount). */
  estimatedInputSavingsPct: number
  externalDetectedCount: number
  externalTotalSessions: number
  externalSyncedSessions: number
  externalSources: ExternalAgentBreakdownRow[]
}

const CACHED_TOKEN_DISCOUNT_FACTOR = 0.85

export function buildCrossAgentSavingsSummary(
  hourlyUsage: EngineHourlyUsage | undefined,
  externalSync: EngineExternalSyncStatus | undefined,
  fallbackCacheHitRatio?: number,
): CrossAgentSavingsSummary {
  const miaoTurns = hourlyUsage?.totals?.turns ?? 0
  const miaoTotalTokens = hourlyUsage?.totals?.tokens ?? 0
  const rawRatio =
    typeof hourlyUsage?.totals?.cache_hit_ratio === "number"
      ? hourlyUsage.totals.cache_hit_ratio
      : fallbackCacheHitRatio
  const cacheHitRatio =
    typeof rawRatio === "number" && Number.isFinite(rawRatio)
      ? Math.max(0, Math.min(1, rawRatio))
      : undefined
  const estimatedInputSavingsPct =
    cacheHitRatio !== undefined ? Math.round(cacheHitRatio * CACHED_TOKEN_DISCOUNT_FACTOR * 100) : 0

  const externalSources: ExternalAgentBreakdownRow[] = (externalSync?.sources ?? []).map((src) => ({
    id: src.id,
    label: src.label || src.id,
    detected: Boolean(src.detected),
    enabled: Boolean(src.enabled),
    sessionCount: src.session_count ?? 0,
    syncedCount: src.synced_count ?? 0,
  }))

  let externalDetectedCount = 0
  let externalTotalSessions = 0
  let externalSyncedSessions = 0
  for (const row of externalSources) {
    if (row.detected) externalDetectedCount += 1
    externalTotalSessions += row.sessionCount
    externalSyncedSessions += row.syncedCount
  }

  return {
    miaoTurns,
    miaoTotalTokens,
    cacheHitRatio,
    estimatedInputSavingsPct,
    externalDetectedCount,
    externalTotalSessions,
    externalSyncedSessions,
    externalSources,
  }
}

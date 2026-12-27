/**
 * Pure presentation helpers for External ACP Agent Host & Capability Honesty UI.
 *
 * Strictly enforces `specs/adr-external-agent-host.md`:
 * - External ACP agents are visually distinguished from miao's native engine.
 * - Undeclared ACP capabilities are never fabricated; they render greyed out
 *   with explicit disabled reasons.
 */

import type {
  EngineAcpCapabilityAffordance,
  EngineAcpProbeResult,
  EngineAcpTrustTier,
} from "@miao/app"

export const DEFAULT_UNPROBED_CAPABILITIES: EngineAcpCapabilityAffordance[] = [
  {
    key: "load_session",
    label: "History restore (session/load)",
    supported: false,
    disabled_reason: "Not probed yet; run Probe to verify whether this agent declares session/load.",
  },
  {
    key: "permission_modes",
    label: "Permission modes",
    supported: false,
    disabled_reason: "Not probed yet; tool calls default to host approval flow.",
  },
  {
    key: "rollback",
    label: "Session rollback",
    supported: false,
    disabled_reason:
      "Not probed yet; rewind affects miao workspace files only and never rolls back external agent internal state.",
  },
  {
    key: "approvals",
    label: "Interactive approvals",
    supported: false,
    disabled_reason: "Not probed yet; host enforces strict permission ceiling.",
  },
]

export function trustBadgeLabel(trust: EngineAcpTrustTier): string {
  if (trust === "official") return "Official"
  if (trust === "community") return "Community"
  return "Custom"
}

export function resolveHonestyMatrix(
  probe: EngineAcpProbeResult | undefined,
): EngineAcpCapabilityAffordance[] {
  if (!probe || !probe.honesty_matrix || probe.honesty_matrix.length === 0) {
    return DEFAULT_UNPROBED_CAPABILITIES
  }
  return probe.honesty_matrix
}

export function isValidSha256Hex(value: string): boolean {
  return /^[0-9a-fA-F]{64}$/.test(value.trim())
}

export function sessionHostIdentity(sessionId: string): {
  kind: "miao" | "external"
  label: string
} {
  if (sessionId.startsWith("ext_") || sessionId.startsWith("acp_")) {
    return { kind: "external", label: "External Agent" }
  }
  return { kind: "miao", label: "miao Engine" }
}

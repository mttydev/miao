import { describe, expect, test } from "bun:test"
import {
  DEFAULT_UNPROBED_CAPABILITIES,
  isValidSha256Hex,
  resolveHonestyMatrix,
  sessionHostIdentity,
  trustBadgeLabel,
} from "./acp-agents"

describe("acp-agents capability honesty helpers", () => {
  test("default unprobed matrix disables all four ADR capabilities with reasons", () => {
    const matrix = resolveHonestyMatrix(undefined)
    expect(matrix).toHaveLength(4)
    expect(matrix).toEqual(DEFAULT_UNPROBED_CAPABILITIES)
    for (const key of ["load_session", "permission_modes", "rollback", "approvals"]) {
      const item = matrix.find((entry) => entry.key === key)
      expect(item?.supported).toBe(false)
      expect(item?.disabled_reason?.length ?? 0).toBeGreaterThan(10)
    }
  })

  test("honors probed capability matrix faithfully without fabricating support", () => {
    const matrix = resolveHonestyMatrix({
      agent: "claude-code",
      reachable: true,
      capabilities: {
        load_session: true,
        permission_modes: false,
        rollback: false,
        approvals: true,
        readonly_declared: false,
      },
      honesty_matrix: [
        { key: "load_session", label: "History restore (session/load)", supported: true },
        {
          key: "permission_modes",
          label: "Permission modes",
          supported: false,
          disabled_reason: "External agent did not declare permission modes.",
        },
        {
          key: "rollback",
          label: "Session rollback",
          supported: false,
          disabled_reason: "External agent did not declare rollback.",
        },
        { key: "approvals", label: "Interactive approvals", supported: true },
      ],
    })
    expect(matrix.find((m) => m.key === "load_session")?.supported).toBe(true)
    expect(matrix.find((m) => m.key === "rollback")?.supported).toBe(false)
    expect(matrix.find((m) => m.key === "rollback")?.disabled_reason).toContain("did not declare")
  })

  test("validates trust labels, sha256 digests, and miao vs external session identity", () => {
    expect(trustBadgeLabel("official")).toBe("Official")
    expect(trustBadgeLabel("community")).toBe("Community")
    expect(trustBadgeLabel("custom")).toBe("Custom")
    expect(isValidSha256Hex("a".repeat(64))).toBe(true)
    expect(isValidSha256Hex("not-a-sha")).toBe(false)
    expect(sessionHostIdentity("ses_123").kind).toBe("miao")
    expect(sessionHostIdentity("ext_claude_123").kind).toBe("external")
    expect(sessionHostIdentity("acp_codex_123").kind).toBe("external")
  })
})

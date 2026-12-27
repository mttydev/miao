import { describe, expect, test } from "bun:test"
import {
  buildResumeInCliCommand,
  buildResumeInMttyCommand,
  formatWindowTitle,
  guardrailToEngineSettings,
  parseGuardrailTier,
  resolveGuardrailTier,
} from "./guardrail"

describe("guardrail tier mapping", () => {
  test("maps engine mode, autoApprove, and sandbox into explicit access tiers", () => {
    expect(resolveGuardrailTier("plan", false, true)).toBe("plan")
    expect(resolveGuardrailTier("plan", true, false)).toBe("plan")
    expect(resolveGuardrailTier("build", false, true)).toBe("ask")
    expect(resolveGuardrailTier("build", false, false)).toBe("ask")
    expect(resolveGuardrailTier("build", true, true)).toBe("assist")
    expect(resolveGuardrailTier("build", true, false)).toBe("full")
  })

  test("converts access tiers back into engine mode, autoApprove, and sandbox settings", () => {
    expect(guardrailToEngineSettings("plan")).toEqual({ mode: "plan", autoApprove: false, sandbox: true })
    expect(guardrailToEngineSettings("ask")).toEqual({ mode: "build", autoApprove: false, sandbox: true })
    expect(guardrailToEngineSettings("assist")).toEqual({ mode: "build", autoApprove: true, sandbox: true })
    expect(guardrailToEngineSettings("full")).toEqual({ mode: "build", autoApprove: true, sandbox: false })
  })

  test("parses stored access tiers safely with ask fallback", () => {
    expect(parseGuardrailTier("plan")).toBe("plan")
    expect(parseGuardrailTier("ask")).toBe("ask")
    expect(parseGuardrailTier("assist")).toBe("assist")
    expect(parseGuardrailTier("full")).toBe("full")
    expect(parseGuardrailTier(null)).toBe("ask")
    expect(parseGuardrailTier("unknown")).toBe("ask")
  })

  test("round-trips every tier atomically without passing through ask", () => {
    for (const tier of ["ask", "assist", "full", "plan"] as const) {
      const cfg = guardrailToEngineSettings(tier)
      expect(resolveGuardrailTier(cfg.mode, cfg.autoApprove, cfg.sandbox)).toBe(tier)
    }
  })
})

describe("formatWindowTitle", () => {
  test("adds unread count prefix only when attentionCount > 0", () => {
    expect(formatWindowTitle(0)).toBe("miao")
    expect(formatWindowTitle(-1)).toBe("miao")
    expect(formatWindowTitle(2)).toBe("(2) miao")
  })
})

describe("buildResumeInCliCommand", () => {
  test("sanitizes session ID and builds CLI resume command", () => {
    expect(buildResumeInCliCommand("ses_abc123")).toBe("miao --session ses_abc123")
    expect(buildResumeInCliCommand(undefined)).toBe("miao")
  })

  test("builds safe mtty session handoff command", () => {
    expect(buildResumeInMttyCommand("/tmp/my repo", "ses_123")).toBe('mtty --cwd "/tmp/my repo" -- miao --session ses_123')
    expect(buildResumeInMttyCommand("/tmp/bad;rm -rf /", "ses_123")).toBe("mtty -- miao --session ses_123")
  })
})

import { describe, expect, test } from "bun:test"
import {
  buildResumeInCliCommand,
  formatWindowTitle,
  guardrailToEngineSettings,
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
})

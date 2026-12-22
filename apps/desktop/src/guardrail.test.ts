import { describe, expect, test } from "bun:test"
import {
  buildResumeInCliCommand,
  formatWindowTitle,
  guardrailToEngineSettings,
  resolveGuardrailTier,
} from "./guardrail"

describe("guardrail tier mapping", () => {
  test("maps engine mode and autoApprove into 3 explicit guardrail tiers", () => {
    expect(resolveGuardrailTier("plan", false)).toBe("plan")
    expect(resolveGuardrailTier("plan", true)).toBe("plan")
    expect(resolveGuardrailTier("build", false)).toBe("ask")
    expect(resolveGuardrailTier("build", true)).toBe("auto")
  })

  test("converts guardrail tiers back into engine mode and autoApprove settings", () => {
    expect(guardrailToEngineSettings("plan")).toEqual({ mode: "plan", autoApprove: false })
    expect(guardrailToEngineSettings("ask")).toEqual({ mode: "build", autoApprove: false })
    expect(guardrailToEngineSettings("auto")).toEqual({ mode: "build", autoApprove: true })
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

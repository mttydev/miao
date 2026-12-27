import { describe, expect, test } from "bun:test"
import { buildHandoffPrompt, classifyModelTier, rankHandoffCandidates } from "./model-handoff"

describe("model-handoff", () => {
  test("classifies reasoning and fast models accurately", () => {
    expect(classifyModelTier("deepseek-reasoner")).toBe("reasoning")
    expect(classifyModelTier("claude-opus-4-1")).toBe("reasoning")
    expect(classifyModelTier("deepseek-v4-1-flash-261202")).toBe("fast")
    expect(classifyModelTier("gpt-4o-mini")).toBe("fast")
    expect(classifyModelTier("custom-local-7b")).toBe("standard")
  })

  test("prioritizes complementary tier and excludes current model", () => {
    const candidates = rankHandoffCandidates({
      currentModel: "deepseek-reasoner",
      currentValue: "openai|deepseek-reasoner|miao-cn",
      history: [
        {
          value: "openai|deepseek-reasoner|miao-cn",
          protocol: "openai",
          model: "deepseek-reasoner",
          route_id: "miao-cn",
          label: "miao-cn/deepseek-reasoner",
          lastUsedAt: 200,
          useCount: 3,
        },
        {
          value: "openai|deepseek-v4-1-flash|miao-cn",
          protocol: "openai",
          model: "deepseek-v4-1-flash",
          route_id: "miao-cn",
          label: "miao-cn/deepseek-v4-1-flash",
          lastUsedAt: 100,
          useCount: 2,
        },
      ],
      catalog: [
        { protocol: "anthropic", model: "claude-opus-4-1", route_id: "anth", model_key: "anth/claude-opus-4-1" },
        { protocol: "openai", model: "gpt-4o-mini", route_id: "oai", model_key: "oai/gpt-4o-mini" },
      ],
    })

    expect(candidates.some((c) => c.model === "deepseek-reasoner")).toBe(false)
    expect(candidates[0]?.model).toBe("deepseek-v4-1-flash")
    expect(candidates[1]?.model).toBe("gpt-4o-mini")
  })

  test("builds localized handoff prompts for build and plan modes", () => {
    const zhBuild = buildHandoffPrompt({
      fromModel: "claude-opus-4-1",
      toModel: "deepseek-v4-1-flash",
      targetMode: "build",
      isZh: true,
    })
    expect(zhBuild).toContain("claude-opus-4-1")
    expect(zhBuild).toContain("deepseek-v4-1-flash")
    expect(zhBuild).toContain("执行")

    const enPlan = buildHandoffPrompt({
      toModel: "deepseek-reasoner",
      targetMode: "plan",
      isZh: false,
    })
    expect(enPlan).toContain("deepseek-reasoner")
    expect(enPlan).toContain("plan")
  })
})

import { describe, expect, test } from "bun:test"
import type { EnginePlanQuota } from "@miao/app"
import {
  countOpenTodos,
  extractSessionTodos,
  formatQuotaAmount,
  formatQuotaProviderTitle,
  resolveProviderMeters,
} from "./inspector-usage"

const sampleQuota: EnginePlanQuota = {
  providers: [
    {
      provider: "commandcode",
      label: "default",
      plan: "max",
      windows: [
        { id: "5h", label: "5 Hour", unit: "credits", used: 0, limit: 45, percent: 0, status: "ok" },
        { id: "monthly", label: "Monthly", unit: "credits", used: 89.3, limit: 150, percent: 59.5, status: "ok" },
      ],
    },
    {
      provider: "zhipuai-coding-plan",
      label: "default",
      plan: "max",
      windows: [
        { id: "5h", label: "credits · 5 Hours", unit: "credits", used: 0, limit: 12000, percent: 0, status: "ok" },
      ],
    },
    {
      provider: "deepseek",
      label: "legacy",
      plan: "",
      windows: [],
      balances: [{ currency: "CNY", amount: 18.42, topped_up: 18.42, granted: 0 }],
    },
  ],
}

describe("inspector-usage", () => {
  test("hides unrelated plan quotas when active provider is a pay-per-use API", () => {
    const volc = resolveProviderMeters(sampleQuota, "volcengine")
    expect(volc.isPlanProvider).toBe(false)
    expect(volc.showPlanQuotaCard).toBe(false)
    expect(volc.matchingPlanRows).toHaveLength(0)
    expect(volc.matchingBalanceRows).toHaveLength(0)

    const ds = resolveProviderMeters(sampleQuota, "deepseek")
    expect(ds.isPlanProvider).toBe(false)
    expect(ds.showPlanQuotaCard).toBe(false)
    expect(ds.matchingPlanRows).toHaveLength(0)
    expect(ds.matchingBalanceRows).toHaveLength(1)
    expect(ds.matchingBalanceRows[0].balances?.[0].amount).toBe(18.42)
  })

  test("shows only the matching plan quota when active provider is a subscription plan", () => {
    const cc = resolveProviderMeters(sampleQuota, "commandcode")
    expect(cc.isPlanProvider).toBe(true)
    expect(cc.showPlanQuotaCard).toBe(true)
    expect(cc.matchingPlanRows).toHaveLength(1)
    expect(cc.matchingPlanRows[0].provider).toBe("commandcode")
  })

  test("formats provider title without replacing it with default", () => {
    expect(formatQuotaProviderTitle({ provider: "commandcode", label: "default" })).toBe("commandcode")
    expect(formatQuotaProviderTitle({ provider: "commandcode", label: "work" })).toBe("commandcode · work")
    expect(formatQuotaProviderTitle({ provider: "zhipuai-coding-plan", label: "zhipuai-coding-plan" })).toBe(
      "zhipuai-coding-plan",
    )
  })

  test("formats quota amounts for non-percent units", () => {
    expect(formatQuotaAmount({ unit: "credits", used: 89.3, limit: 150 })).toBe("89.3 / 150")
    expect(formatQuotaAmount({ unit: "percent", used: 41, limit: 100 })).toBeUndefined()
  })

  test("extracts todos from both nested engine state shape and flat arrays", () => {
    expect(
      extractSessionTodos({
        todos: {
          revision: 12,
          value: {
            todos: [
              { id: "1", content: "测试步骤清单显示", status: "in_progress", priority: "medium" },
              { id: "2", content: "验证完成状态", status: "completed", priority: "high" },
            ],
          },
        },
      }),
    ).toHaveLength(2)

    expect(
      extractSessionTodos({
        todos: {
          revision: 4,
          value: [{ id: "1", content: "legacy flat array", status: "pending", priority: "low" }],
        },
      }),
    ).toHaveLength(1)

    expect(extractSessionTodos({ todos: null, goal: null, plan: null })).toEqual([])
    expect(extractSessionTodos(undefined)).toEqual([])
  })

  test("counts only open todos so completed checklists clear badges", () => {
    expect(
      countOpenTodos([
        { id: "1", content: "done", status: "completed", priority: "medium" },
        { id: "2", content: "dropped", status: "cancelled", priority: "low" },
      ]),
    ).toBe(0)
    expect(
      countOpenTodos([
        { id: "1", content: "done", status: "completed", priority: "medium" },
        { id: "2", content: "active", status: "in_progress", priority: "high" },
        { id: "3", content: "next", status: "pending", priority: "low" },
      ]),
    ).toBe(2)
  })

  test("projects connected miao.biz wallet balance into miao-cn provider meters", () => {
    const res = resolveProviderMeters(sampleQuota, "miao-cn", {
      connected: true,
      user_name: "dingtangyiyi",
      currency: "CNY",
      used: 0.002138,
      limit: 0.01,
    })
    expect(res.isPlanProvider).toBe(false)
    expect(res.matchingBalanceRows).toHaveLength(1)
    expect(res.matchingBalanceRows[0].provider).toBe("miao-cn")
    expect(res.matchingBalanceRows[0].label).toBe("dingtangyiyi")
    expect(res.matchingBalanceRows[0].balances?.[0].currency).toBe("CNY")
    expect(res.matchingBalanceRows[0].balances?.[0].amount).toBeCloseTo(0.007862, 6)
    expect(res.matchingBalanceRows[0].balances?.[0].used).toBeCloseTo(0.002138, 6)
    expect(res.matchingBalanceRows[0].balances?.[0].total).toBe(0.01)

    const disconnected = resolveProviderMeters(sampleQuota, "miao-cn", { connected: false })
    expect(disconnected.matchingBalanceRows).toHaveLength(0)
  })
})

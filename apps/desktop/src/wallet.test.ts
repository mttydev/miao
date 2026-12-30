import type { EngineModelRow } from "@miao/app"
import { describe, expect, test } from "bun:test"
import type { MiaoAccountStatus } from "./providers-modal"
import {
  getMiaoPricingWindow,
  isMiaoWalletDepleted,
  isQuotaExhaustedMessage,
  pickAutoSyncedWalletModel,
  summarizeMiaoWallet,
} from "./wallet"

const baseWallet: MiaoAccountStatus = {
  connected: true,
  user_name: "dingzg",
  hub_url: "https://hub.miao.biz",
  currency: "CNY",
  used: 12.34,
  limit: 100,
  models: ["deepseek-v4-1-flash-261214", "glm-5.4"],
  topup_url: "https://miao.biz/zh/account/topup/",
  source: "account-token",
  newly_synced: false,
}

const rowValue = (row: EngineModelRow) => (row.provider ? `${row.provider}/${row.id}` : row.id)

describe("summarizeMiaoWallet", () => {
  test("computes remaining balance and usage percentage when limit is present", () => {
    const summary = summarizeMiaoWallet(baseWallet, true)
    expect(summary.symbol).toBe("¥")
    expect(summary.remaining).toBeCloseTo(87.66, 2)
    expect(summary.pillText).toBe("¥87.66")
    expect(summary.headlineLabel).toBe("可用余额")
    expect(summary.headlineAmount).toBe("¥87.66")
    expect(summary.usedPct).toBeCloseTo(12.34, 2)
    expect(summary.detailText).toBe("已用 ¥12.34 / 总额度 ¥100.00")
  })

  test("falls back cleanly to spent summary when limit is null", () => {
    const summary = summarizeMiaoWallet({ ...baseWallet, limit: null, used: 3.5 }, false)
    expect(summary.remaining).toBeUndefined()
    expect(summary.pillText).toBe("Used ¥3.50")
    expect(summary.headlineLabel).toBe("Total spent")
    expect(summary.headlineAmount).toBe("¥3.50")
  })
})

describe("pickAutoSyncedWalletModel", () => {
  const catalog: EngineModelRow[] = [
    { id: "gpt-5.4", provider: "openai", name: "GPT-5.4" },
    { id: "glm-5.4", provider: "miao-cn", name: "GLM 5.4" },
    { id: "deepseek-v4-1-flash-261214", provider: "miao-cn", name: "DeepSeek V4.1 Flash" },
  ]

  test("selects preferred wallet model when current model is unset", () => {
    expect(pickAutoSyncedWalletModel(baseWallet, catalog, "", rowValue)).toBe("miao-cn/deepseek-v4-1-flash-261214")
  })

  test("preserves existing valid model unless forceSelect is true", () => {
    expect(pickAutoSyncedWalletModel(baseWallet, catalog, "openai/gpt-5.4", rowValue)).toBeUndefined()
    expect(pickAutoSyncedWalletModel(baseWallet, catalog, "openai/gpt-5.4", rowValue, true)).toBe(
      "miao-cn/deepseek-v4-1-flash-261214",
    )
  })

  test("selects wallet model if stored model no longer exists in catalog", () => {
    expect(pickAutoSyncedWalletModel(baseWallet, catalog, "anthropic/deleted-model", rowValue)).toBe(
      "miao-cn/deepseek-v4-1-flash-261214",
    )
  })

  test("matches real EngineModelRow shape (route_id/protocol/model/model_key)", () => {
    const engineRowValue = (row: EngineModelRow) => {
      const route = String(row.route_id ?? row.protocol ?? "")
      const model = String(row.model ?? "")
      return route ? `${route}/${model}` : model
    }
    const realCatalog: EngineModelRow[] = [
      { route_id: "openai", protocol: "openai", model: "gpt-5.4", model_key: "openai/gpt-5.4" },
      { route_id: "miao-cn", protocol: "openai", model: "glm-5.4", model_key: "miao-cn/glm-5.4" },
      {
        route_id: "miao-cn",
        protocol: "openai",
        model: "deepseek-v4-1-flash-261214",
        model_key: "miao-cn/deepseek-v4-1-flash-261214",
      },
    ]
    expect(pickAutoSyncedWalletModel(baseWallet, realCatalog, "", engineRowValue)).toBe(
      "miao-cn/deepseek-v4-1-flash-261214",
    )
  })
})

describe("getMiaoPricingWindow", () => {
  test("classifies weekday peak and lunch/evening/weekend off-peak in UTC+8", () => {
    // Thu 2026-12-24 10:30 UTC+8 -> 02:30 UTC (morning peak)
    const morningPeak = getMiaoPricingWindow(new Date("2026-12-24T02:30:00Z"), true)
    expect(morningPeak.isPeak).toBe(true)
    expect(morningPeak.shortLabel).toBe("峰")
    expect(morningPeak.nextChangeText).toBe("12:00 切谷时")
    expect(morningPeak.tooltip).toContain("¥1.50")
    expect(morningPeak.tooltip).toContain("¥6.00")

    // Thu 2026-12-24 12:15 UTC+8 -> 04:15 UTC (lunch off-peak)
    const lunchOff = getMiaoPricingWindow(new Date("2026-12-24T04:15:00Z"), true)
    expect(lunchOff.isPeak).toBe(false)
    expect(lunchOff.shortLabel).toBe("谷")
    expect(lunchOff.badgeLabel).toBe("谷时·半价")
    expect(lunchOff.nextChangeText).toBe("14:00 切峰时")
    expect(lunchOff.tooltip).toContain("¥0.75")
    expect(lunchOff.tooltip).toContain("¥3.00")

    // Thu 2026-12-24 17:30 UTC+8 -> 09:30 UTC (afternoon peak)
    const afternoonPeak = getMiaoPricingWindow(new Date("2026-12-24T09:30:00Z"), true)
    expect(afternoonPeak.isPeak).toBe(true)
    expect(afternoonPeak.nextChangeText).toBe("18:00 切谷时")

    // Fri 2026-12-25 19:00 UTC+8 -> 11:00 UTC (Friday evening off-peak -> Mon 09:00)
    const friEvening = getMiaoPricingWindow(new Date("2026-12-25T11:00:00Z"), true)
    expect(friEvening.isPeak).toBe(false)
    expect(friEvening.nextChangeText).toBe("周一 09:00 切峰时")

    // Sat 2026-12-26 10:00 UTC+8 -> 02:00 UTC (weekend off-peak all day)
    const saturday = getMiaoPricingWindow(new Date("2026-12-26T02:00:00Z"), true)
    expect(saturday.isPeak).toBe(false)
    expect(saturday.nextChangeText).toBe("周一 09:00 切峰时")
  })
})

describe("isMiaoWalletDepleted", () => {
  test("returns true when miao-cn is active and remaining balance is 0", () => {
    expect(isMiaoWalletDepleted({ ...baseWallet, limit: 0, used: 0 }, "miao-cn")).toBe(true)
    expect(isMiaoWalletDepleted({ ...baseWallet, limit: 5, used: 5 }, "miao-cn")).toBe(true)
    expect(isMiaoWalletDepleted({ ...baseWallet, limit: 5, used: 5.2 }, "MIAO-CN")).toBe(true)
  })

  test("returns false when balance is positive, limit is null, disconnected, or using BYO provider", () => {
    expect(isMiaoWalletDepleted(baseWallet, "miao-cn")).toBe(false)
    expect(isMiaoWalletDepleted({ ...baseWallet, limit: null, used: 0 }, "miao-cn")).toBe(false)
    expect(isMiaoWalletDepleted({ ...baseWallet, connected: false, limit: 0, used: 0 }, "miao-cn")).toBe(false)
    expect(isMiaoWalletDepleted({ ...baseWallet, limit: 0, used: 0 }, "openai")).toBe(false)
    expect(isMiaoWalletDepleted(undefined, "miao-cn")).toBe(false)
  })
})

describe("isQuotaExhaustedMessage", () => {
  test("matches quota exhaustion errors in English and Chinese", () => {
    expect(isQuotaExhaustedMessage('HTTP 429 {"error":{"type":"quota_exceeded"}}')).toBe(true)
    expect(isQuotaExhaustedMessage("insufficient_quota")).toBe(true)
    expect(isQuotaExhaustedMessage("当前 miao.biz 账户余额为 ¥0.00，请先充值")).toBe(true)
    expect(isQuotaExhaustedMessage("network timeout")).toBe(false)
  })
})

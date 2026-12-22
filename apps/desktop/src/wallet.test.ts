import type { EngineModelRow } from "@miao/app"
import { describe, expect, test } from "bun:test"
import type { MiaoAccountStatus } from "./providers-modal"
import { pickAutoSyncedWalletModel, summarizeMiaoWallet } from "./wallet"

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
})

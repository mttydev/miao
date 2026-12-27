import { describe, expect, test } from "bun:test"
import {
  evaluateBudgetStatus,
  loadSessionBudgetGuard,
  saveSessionBudgetGuard,
} from "./budget-guard"

describe("budget-guard", () => {
  test("persists and reloads budget guard safely with corrupted fallback", () => {
    const map = new Map<string, string>()
    const store = {
      getItem: (k: string) => map.get(k) ?? null,
      setItem: (k: string, v: string) => void map.set(k, v),
    }

    expect(loadSessionBudgetGuard("CNY", store)).toEqual({ enabled: false, limit: 5, currency: "CNY" })
    saveSessionBudgetGuard({ enabled: true, limit: 10, currency: "CNY" }, store)
    expect(loadSessionBudgetGuard("CNY", store)).toEqual({ enabled: true, limit: 10, currency: "CNY" })

    map.set("miao.desktop.sessionBudgetGuard.v1", "{bad json")
    expect(loadSessionBudgetGuard("USD", store)).toEqual({ enabled: false, limit: 2, currency: "USD" })
  })

  test("classifies ok, warn (>=80%), and exceeded (>=100%) states accurately", () => {
    const guard = { enabled: true, limit: 5, currency: "CNY" }
    expect(evaluateBudgetStatus(0, { ...guard, enabled: false })).toEqual({ status: "off", percent: 0 })
    expect(evaluateBudgetStatus(2.5, guard)).toEqual({ status: "ok", percent: 50 })
    expect(evaluateBudgetStatus(4.2, guard)).toEqual({ status: "warn", percent: 84 })
    expect(evaluateBudgetStatus(5.5, guard)).toEqual({ status: "exceeded", percent: 100 })
  })
})

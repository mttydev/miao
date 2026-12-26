import { describe, expect, test } from "bun:test"
import { distanceFromBottom, isNearBottom, shouldFollowBottom } from "./scroll-follow"

describe("scroll-follow", () => {
  test("computes distance from bottom safely without negative values", () => {
    expect(distanceFromBottom({ scrollHeight: 2400, scrollTop: 1800, clientHeight: 600 })).toBe(0)
    expect(distanceFromBottom({ scrollHeight: 2400, scrollTop: 0, clientHeight: 600 })).toBe(1800)
    expect(distanceFromBottom({ scrollHeight: 400, scrollTop: 0, clientHeight: 600 })).toBe(0)
  })

  test("detects near-bottom state against threshold", () => {
    expect(isNearBottom({ scrollHeight: 2400, scrollTop: 1700, clientHeight: 600 })).toBe(true)
    expect(isNearBottom({ scrollHeight: 2400, scrollTop: 1620, clientHeight: 600 })).toBe(false)
    expect(isNearBottom({ scrollHeight: 2400, scrollTop: 0, clientHeight: 600 })).toBe(false)
  })

  test("follows bottom when pinned even if newly switched session starts at scrollTop=0", () => {
    const topOfLongSession = { scrollHeight: 5000, scrollTop: 0, clientHeight: 700 }
    expect(shouldFollowBottom(true, topOfLongSession)).toBe(true)
    expect(shouldFollowBottom(false, topOfLongSession)).toBe(false)
  })

  test("follows bottom when user is near bottom even if pinned was cleared", () => {
    const nearEnd = { scrollHeight: 5000, scrollTop: 4200, clientHeight: 700 }
    expect(shouldFollowBottom(false, nearEnd)).toBe(true)
  })
})

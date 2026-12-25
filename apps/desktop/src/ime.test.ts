import { describe, expect, test } from "bun:test"
import { createImeGuard } from "./ime"

describe("createImeGuard", () => {
  test("treats active composition and keyCode 229 as composing, but allows immediate Enter after compositionend on Chromium/WebView2", () => {
    const guard = createImeGuard({ postCompositionWindowMs: 0 })
    expect(guard.isImeComposing({ isComposing: false, keyCode: 13 })).toBe(false)

    guard.onCompositionStart()
    expect(guard.isImeComposing({ isComposing: false, keyCode: 13 })).toBe(true)

    guard.onCompositionEnd()
    // Pressing Enter right after Space commits Chinese text should immediately send.
    expect(guard.isImeComposing({ isComposing: false, keyCode: 13 })).toBe(false)

    // Real IME key events remain guarded.
    expect(guard.isImeComposing({ isComposing: true, keyCode: 13 })).toBe(true)
    expect(guard.isImeComposing({ isComposing: false, keyCode: 229 })).toBe(true)
  })

  test("honors short post-composition window only when configured for WebKit", async () => {
    const guard = createImeGuard({ postCompositionWindowMs: 25 })
    guard.onCompositionStart()
    guard.onCompositionEnd()
    expect(guard.isImeComposing({ isComposing: false, keyCode: 13 })).toBe(true)
    await Bun.sleep(35)
    expect(guard.isImeComposing({ isComposing: false, keyCode: 13 })).toBe(false)
  })

  test("self-heals stuck composing state when a non-composing input event arrives", () => {
    const guard = createImeGuard({ postCompositionWindowMs: 0 })
    guard.onCompositionStart()
    expect(guard.isImeComposing({ isComposing: false, keyCode: 13 })).toBe(true)
    guard.onInput(false)
    expect(guard.isImeComposing({ isComposing: false, keyCode: 13 })).toBe(false)
  })
})

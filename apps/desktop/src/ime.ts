import { createSignal } from "solid-js"

function detectSafariWebKit(): boolean {
  if (typeof navigator === "undefined") return false
  const ua = navigator.userAgent
  return /AppleWebKit/i.test(ua) && !/Chrome|Chromium|Edg/i.test(ua)
}

/**
 * Track an IME composition cleanly across WebView2 (Chromium) and WKWebView (Safari).
 *
 * On Chromium/WebView2, Enter confirming an IME candidate fires keydown with
 * `isComposing === true` / `keyCode === 229` before `compositionend`; using a
 * post-`compositionend` timeout there breaks fast typists who press Space -> Enter
 * to send, causing Enter to fall through and insert a newline.
 *
 * Only macOS WKWebView fires a same-tick trailing keydown after `compositionend`,
 * so we keep a short 25ms guard strictly on Safari/WebKit.
 *
 * macOS WKWebView can also drop `compositionend` when a native sheet/dialog
 * (such as the file attachment picker) or IME candidate click interrupts composition,
 * leaving `composing()` stuck `true`. Self-heal stale composition state when a
 * non-IME keydown arrives after `staleCompositionMs` without composition activity.
 */
export function createImeGuard(options?: { postCompositionWindowMs?: number; staleCompositionMs?: number }) {
  const [composing, setComposing] = createSignal(false)
  const windowMs = options?.postCompositionWindowMs ?? (detectSafariWebKit() ? 25 : 0)
  const staleMs = options?.staleCompositionMs ?? 1500
  let endedAt = 0
  let lastComposeAt = 0

  const reset = () => {
    setComposing(false)
    lastComposeAt = 0
  }

  return {
    composing,
    reset,
    isImeComposing: (event: Pick<KeyboardEvent, "isComposing" | "keyCode">) => {
      if (event.isComposing || event.keyCode === 229) return true
      const now = Date.now()
      if (windowMs > 0 && now - endedAt < windowMs) return true
      if (!composing()) return false
      if (staleMs > 0 && lastComposeAt > 0 && now - lastComposeAt >= staleMs) {
        reset()
        return false
      }
      return true
    },
    onCompositionStart: () => {
      lastComposeAt = Date.now()
      setComposing(true)
    },
    onCompositionUpdate: () => {
      lastComposeAt = Date.now()
      setComposing(true)
    },
    onCompositionEnd: () => {
      setComposing(false)
      lastComposeAt = 0
      endedAt = Date.now()
    },
    onInput: (isComposing?: boolean) => {
      if (isComposing === false && composing()) reset()
    },
    onBlur: reset,
  }
}

export type ImeGuard = ReturnType<typeof createImeGuard>

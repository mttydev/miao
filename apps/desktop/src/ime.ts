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
 */
export function createImeGuard(options?: { postCompositionWindowMs?: number }) {
  const [composing, setComposing] = createSignal(false)
  const windowMs = options?.postCompositionWindowMs ?? (detectSafariWebKit() ? 25 : 0)
  let endedAt = 0
  return {
    composing,
    isImeComposing: (event: Pick<KeyboardEvent, "isComposing" | "keyCode">) =>
      event.isComposing || composing() || event.keyCode === 229 || (windowMs > 0 && Date.now() - endedAt < windowMs),
    onCompositionStart: () => setComposing(true),
    onCompositionUpdate: () => setComposing(true),
    onCompositionEnd: () => {
      setComposing(false)
      endedAt = Date.now()
    },
    onInput: (isComposing?: boolean) => {
      if (isComposing === false && composing()) setComposing(false)
    },
    onBlur: () => setComposing(false),
  }
}

export type ImeGuard = ReturnType<typeof createImeGuard>

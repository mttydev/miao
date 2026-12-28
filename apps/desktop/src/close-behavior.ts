export type CloseAction = "minimize" | "quit"
export type CloseBehavior = "ask" | CloseAction
export type CloseDecision = "prompt" | CloseAction

export const CLOSE_BEHAVIOR_STORAGE_KEY = "miao.desktop.closeBehavior.v1"

type StorageLike = Pick<Storage, "getItem" | "setItem">

export function isMacPlatform(platform?: string | null): boolean {
  if (platform) return /mac|darwin/i.test(platform)
  if (typeof navigator === "undefined") return false
  return /mac/i.test(navigator.platform || navigator.userAgent)
}

export function isWindowsPlatform(platform?: string | null): boolean {
  if (platform) return /win/i.test(platform)
  if (typeof navigator === "undefined") return false
  return /win/i.test(navigator.platform || navigator.userAgent)
}

export function shouldHideWindowOnClose(platform?: string | null): boolean {
  return isMacPlatform(platform) || isWindowsPlatform(platform)
}

export function recommendedCloseAction(platform?: string | null): CloseAction {
  return isMacPlatform(platform) ? "minimize" : "quit"
}

export function readCloseBehavior(storage?: StorageLike | null): CloseBehavior {
  const store = storage ?? (typeof localStorage !== "undefined" ? localStorage : undefined)
  if (!store) return "ask"
  const raw = store.getItem(CLOSE_BEHAVIOR_STORAGE_KEY)
  if (raw === "minimize" || raw === "quit" || raw === "ask") return raw
  return "ask"
}

export function writeCloseBehavior(behavior: CloseBehavior, storage?: StorageLike | null): void {
  const store = storage ?? (typeof localStorage !== "undefined" ? localStorage : undefined)
  if (!store) return
  store.setItem(CLOSE_BEHAVIOR_STORAGE_KEY, behavior)
}

export function resolveCloseDecision(behavior: CloseBehavior): CloseDecision {
  if (behavior === "minimize" || behavior === "quit") return behavior
  return "prompt"
}

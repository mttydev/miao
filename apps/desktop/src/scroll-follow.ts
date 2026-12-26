export type ScrollMetrics = {
  scrollHeight: number
  scrollTop: number
  clientHeight: number
}

export const NEAR_BOTTOM_THRESHOLD_PX = 180

export function distanceFromBottom(metrics: ScrollMetrics): number {
  return Math.max(0, metrics.scrollHeight - metrics.scrollTop - metrics.clientHeight)
}

export function isNearBottom(metrics: ScrollMetrics, threshold = NEAR_BOTTOM_THRESHOLD_PX): boolean {
  return distanceFromBottom(metrics) < threshold
}

/**
 * Decides whether the transcript viewport should pin to the latest message.
 * When `pinned` is armed (session switch, transcript mount, or prompt submit),
 * always scrolls to the bottom even if `scrollTop` is currently `0`.
 */
export function shouldFollowBottom(
  pinned: boolean,
  metrics: ScrollMetrics,
  threshold = NEAR_BOTTOM_THRESHOLD_PX,
): boolean {
  if (pinned) return true
  return isNearBottom(metrics, threshold)
}

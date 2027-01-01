import type { EngineEvent } from "@miao/app"
import { deriveSessionView } from "./events"

export type WelcomeScreenInput = {
  selected?: string
  loadingSession: boolean
  switchingWorkspace?: boolean
  timelineLength: number
  running: boolean
  hasStreaming: boolean
  hasPending: boolean
}

export function hasCachedTranscript(events: EngineEvent[] | undefined): boolean {
  if (!events || events.length === 0) return false
  return deriveSessionView(events).timeline.length > 0
}

export function shouldShowWelcome(input: WelcomeScreenInput): boolean {
  if (input.loadingSession) return false
  if (!input.selected) return true
  if (input.switchingWorkspace) return false
  return input.timelineLength === 0 && !input.running && !input.hasStreaming && !input.hasPending
}

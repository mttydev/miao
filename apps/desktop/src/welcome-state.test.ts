import type { EngineEvent } from "@miao/app"
import { describe, expect, test } from "bun:test"
import { hasCachedTranscript, shouldShowWelcome } from "./welcome-state"

describe("welcome-state", () => {
  test("never shows welcome screen while a session is loading or switching workspaces", () => {
    expect(
      shouldShowWelcome({
        selected: "ses_123",
        loadingSession: true,
        switchingWorkspace: false,
        timelineLength: 0,
        running: false,
        hasStreaming: false,
        hasPending: false,
      }),
    ).toBe(false)

    expect(
      shouldShowWelcome({
        selected: "ses_123",
        loadingSession: false,
        switchingWorkspace: true,
        timelineLength: 0,
        running: false,
        hasStreaming: false,
        hasPending: false,
      }),
    ).toBe(false)
  })

  test("shows welcome screen when no session is selected or a loaded draft session is empty", () => {
    expect(
      shouldShowWelcome({
        selected: undefined,
        loadingSession: false,
        timelineLength: 0,
        running: false,
        hasStreaming: false,
        hasPending: false,
      }),
    ).toBe(true)

    expect(
      shouldShowWelcome({
        selected: "ses_empty",
        loadingSession: false,
        timelineLength: 0,
        running: false,
        hasStreaming: false,
        hasPending: false,
      }),
    ).toBe(true)
  })

  test("hides welcome screen once transcript, stream, run, or pending actions exist", () => {
    expect(
      shouldShowWelcome({
        selected: "ses_123",
        loadingSession: false,
        timelineLength: 2,
        running: false,
        hasStreaming: false,
        hasPending: false,
      }),
    ).toBe(false)

    expect(
      shouldShowWelcome({
        selected: "ses_123",
        loadingSession: false,
        timelineLength: 0,
        running: true,
        hasStreaming: false,
        hasPending: false,
      }),
    ).toBe(false)
  })

  test("treats metadata-only cached events as not having a renderable transcript", () => {
    const metadataOnly: EngineEvent[] = [
      { seq: 1, kind: "session.created", data: { title: "Demo" } },
      { seq: 2, kind: "model.selected", data: { protocol: "miao-cn", model: "deepseek-v4" } },
    ]
    expect(hasCachedTranscript(undefined)).toBe(false)
    expect(hasCachedTranscript([])).toBe(false)
    expect(hasCachedTranscript(metadataOnly)).toBe(false)

    const withMessage: EngineEvent[] = [
      ...metadataOnly,
      { seq: 3, kind: "message.committed", data: { role: "assistant", content: [{ type: "text", text: "Hello" }] } },
    ]
    expect(hasCachedTranscript(withMessage)).toBe(true)
  })
})

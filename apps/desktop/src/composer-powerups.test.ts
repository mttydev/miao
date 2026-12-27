import { describe, expect, test } from "bun:test"
import type { TimelineItem } from "./events"
import {
  LARGE_PASTE_THRESHOLD_BYTES,
  buildLargePasteSpec,
  findTimelineMatches,
  formatByteSize,
  isLocalVoiceSupported,
  shouldConvertPasteToBlob,
  utf8ByteLength,
  utf8ToBase64,
} from "./composer-powerups"

describe("composer-powerups", () => {
  test("detects large pastes above 32 KiB using UTF-8 byte length", () => {
    expect(shouldConvertPasteToBlob("short prompt")).toBe(false)
    expect(shouldConvertPasteToBlob("a".repeat(LARGE_PASTE_THRESHOLD_BYTES))).toBe(false)
    expect(shouldConvertPasteToBlob("a".repeat(LARGE_PASTE_THRESHOLD_BYTES + 1))).toBe(true)

    // Multi-byte CJK chars (3 bytes each) exceed 32 KiB with ~11k chars
    const cjkLarge = "喵".repeat(12_000)
    expect(utf8ByteLength(cjkLarge)).toBe(36_000)
    expect(shouldConvertPasteToBlob(cjkLarge)).toBe(true)
  })

  test("builds managed Blob spec with lossless chunked base64 encoding", () => {
    const sample = `${"line of log output 12345\n".repeat(1600)}中文结尾`
    const spec = buildLargePasteSpec(sample, 2)
    expect(spec.name).toBe("pasted-text-2.txt")
    expect(spec.mime).toBe("text/plain")
    expect(spec.lines).toBe(1601)
    expect(spec.size).toBeGreaterThan(LARGE_PASTE_THRESHOLD_BYTES)
    const decoded = new TextDecoder().decode(Uint8Array.from(atob(spec.dataBase64), (c) => c.charCodeAt(0)))
    expect(decoded).toBe(sample)
    expect(utf8ToBase64("hello")).toBe("aGVsbG8=")
    expect(formatByteSize(36_864)).toBe("36.0 KB")
  })

  test("finds bounded case-insensitive matches across timeline items", () => {
    const timeline: TimelineItem[] = [
      { kind: "user", id: "u1", seq: 1, text: "Fix the Windows close handler", attachments: [] },
      { kind: "thinking", id: "t1", seq: 2, text: "Checking Tauri capabilities json" },
      {
        kind: "toolGroup",
        id: "g1",
        seq: 3,
        calls: [
          {
            id: "c1",
            seq: 3,
            tool: "shell",
            resource: "rg allow-destroy",
            isError: false,
            status: "done",
            kind: "terminal",
          },
        ],
      },
      { kind: "assistant", id: "a1", seq: 4, text: "Added core:window:allow-destroy on Windows." },
    ]
    const matches = findTimelineMatches(timeline, "windows")
    expect(matches.map((m) => m.timelineIndex)).toEqual([0, 3])

    const toolMatches = findTimelineMatches(timeline, "allow-destroy")
    expect(toolMatches.map((m) => m.timelineIndex)).toEqual([2, 3])

    const capped = findTimelineMatches(timeline, "e", 2)
    expect(capped).toHaveLength(2)
  })

  test("reports local voice support safely outside browser window", () => {
    expect(typeof isLocalVoiceSupported()).toBe("boolean")
  })
})

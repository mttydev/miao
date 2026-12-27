import { describe, expect, test } from "bun:test"
import { appendTerminalOutput, cleanTerminalChunk, tailTerminalLines } from "./terminal-ansi"

describe("terminal-ansi", () => {
  test("strips OSC and CSI ANSI escape sequences cleanly", () => {
    const raw = "\u001b]0;miao shell\u0007\u001b[32mPASS\u001b[0m tests\r\n"
    expect(cleanTerminalChunk(raw)).toBe("PASS tests\n")
  })

  test("collapses carriage-return progress spinners and caps buffer length", () => {
    const out = appendTerminalOutput("", "building 10%\rbuilding 50%\rbuilding 100%\ndone")
    expect(out).toBe("building 100%\ndone")

    const capped = appendTerminalOutput("a".repeat(20), "b".repeat(20), 15)
    expect(capped).toBe("b".repeat(15))
  })

  test("extracts trailing lines for sending terminal output to AI", () => {
    const text = Array.from({ length: 10 }, (_, i) => `line ${i + 1}`).join("\n")
    expect(tailTerminalLines(text, 3)).toBe("line 8\nline 9\nline 10")
  })
})

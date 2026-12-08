import { afterEach, describe, expect, test } from "bun:test"
import { chmod, mkdtemp, readFile, rm, writeFile } from "node:fs/promises"
import os from "node:os"
import path from "node:path"
import { MttyBridge } from "../src/mtty-bridge"

const tempDirs: string[] = []

afterEach(async () => {
  while (tempDirs.length > 0) {
    const dir = tempDirs.pop()
    if (dir) await rm(dir, { recursive: true, force: true })
  }
})

async function createFakeCli(options: { screenText?: string } = {}) {
  const dir = await mkdtemp(path.join(os.tmpdir(), "mtty-bridge-test-"))
  tempDirs.push(dir)
  const logFile = path.join(dir, "calls.jsonl")
  const cliPath = path.join(dir, "fake-mtty-cli")
  const screenJson = JSON.stringify({ text: options.screenText ?? "" })
  const script = `#!/usr/bin/env bash
set -euo pipefail
python3 - "$1" "$@" <<'PY'
import json, sys
args = sys.argv[2:]
with open(${JSON.stringify(logFile)}, "a", encoding="utf-8") as f:
    f.write(json.dumps(args) + "\\n")
if len(args) >= 2 and args[0] == "pane" and args[1] == "screen":
    print(${JSON.stringify(screenJson)})
elif len(args) >= 2 and args[0] == "pane" and args[1] == "list":
    print(json.dumps({"panes": [{"id": "pane1", "kind": "terminal", "title": "shell 1"}]}))
elif len(args) >= 2 and args[0] == "agent" and args[1] == "sessions":
    print(json.dumps({"sessions": []}))
else:
    print(json.dumps({"ok": True}))
PY
`
  await writeFile(cliPath, script, "utf8")
  await chmod(cliPath, 0o755)
  const readCalls = async (): Promise<string[][]> => {
    const raw = await readFile(logFile, "utf8").catch(() => "")
    return raw
      .split("\n")
      .map((line) => line.trim())
      .filter(Boolean)
      .map((line) => JSON.parse(line) as string[])
  }
  return { dir, cliPath, readCalls }
}

function sentDataPayloads(calls: readonly string[][]): string[] {
  return calls
    .filter((args) => args[0] === "pane" && args[1] === "send")
    .map((args) => {
      const idx = args.indexOf("--data")
      return idx >= 0 ? (args[idx + 1] ?? "") : ""
    })
}

describe("MttyBridge modal dismissal", () => {
  test("sendPrompt dismisses an open Models & Quota overlay before typing user text", async () => {
    const { dir, cliPath, readCalls } = await createFakeCli({ screenText: "" })
    const scrollbackDir = path.join(dir, "scrollback")
    await Bun.write(
      path.join(scrollbackDir, "pane1.ansi"),
      [
        "└ Models & Quota",
        "GEMINI MODELS",
        "  ↑/↓ Scroll · pgup/pgdown Page",
        "  esc Close",
        "                                                      Gemini 4 Neon · high",
      ].join("\n"),
    )

    const bridge = MttyBridge.make({ cli: cliPath, scrollbackDir })
    await bridge.sendPrompt("pane1", "hello from mobile")

    const payloads = sentDataPayloads(await readCalls())
    expect(payloads).toEqual(["\x1b", "hello from mobile", "\r"])
  })

  test("sendPrompt does not send Escape when no modal dismiss hint is shown", async () => {
    const { dir, cliPath, readCalls } = await createFakeCli({
      screenText: [">", "? for shortcuts                                       Gemini 4 Neon · high"].join("\n"),
    })

    const bridge = MttyBridge.make({ cli: cliPath, scrollbackDir: path.join(dir, "scrollback") })
    await bridge.sendPrompt("pane1", "normal prompt")

    const payloads = sentDataPayloads(await readCalls())
    expect(payloads).toEqual(["normal prompt", "\r"])
  })

  test("sendImmediate dismisses an open modal overlay before sending text and Alt+M to agy", async () => {
    const { dir, cliPath, readCalls } = await createFakeCli({
      screenText: [
        "agy --dangerously-skip-permissions",
        "└ Models & Quota",
        "  esc Close",
      ].join("\n"),
    })

    const bridge = MttyBridge.make({ cli: cliPath, scrollbackDir: path.join(dir, "scrollback") })
    await bridge.sendImmediate?.("pane1", "urgent follow-up")

    const payloads = sentDataPayloads(await readCalls())
    expect(payloads).toEqual(["\x1b", "urgent follow-up", "\x1bm"])
  })

  test("runCommand always sends Escape after /usage on AI TUIs even when pane.screen lags behind", async () => {
    const { dir, cliPath, readCalls } = await createFakeCli({ screenText: "" })
    const scrollbackDir = path.join(dir, "scrollback")
    // Simulates standalone mtty where pane.screen returns "" and pane1.ansi
    // has not yet hit its periodic 60s flush during the 3.4s command poll.
    await Bun.write(
      path.join(scrollbackDir, "pane1.ansi"),
      [
        "──────────────────────────────────────────────────────────────────────────",
        ">",
        "──────────────────────────────────────────────────────────────────────────",
        "? for shortcuts                                       Gemini 4 Neon · high",
      ].join("\n"),
    )

    const bridge = MttyBridge.make({ cli: cliPath, scrollbackDir })
    await bridge.runCommand?.("pane1", "/usage")

    const payloads = sentDataPayloads(await readCalls())
    expect(payloads[0]).toBe("/usage")
    expect(payloads[1]).toBe("\r")
    expect(payloads[payloads.length - 1]).toBe("\x1b")
  })
})

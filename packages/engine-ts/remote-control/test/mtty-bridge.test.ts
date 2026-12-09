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

  test("runCommand uses non-interactive agy usage even while pane is busy and never touches the live pane", async () => {
    const { dir, cliPath, readCalls } = await createFakeCli({ screenText: "" })
    const scrollbackDir = path.join(dir, "scrollback")
    await Bun.write(
      path.join(scrollbackDir, "pane1.ansi"),
      [
        "agy --dangerously-skip-permissions",
        "○ Thought for 18.2s (Working on user request...)",
        "● Ran (grep -rn SelectableText)",
        "esc to interrupt                                      Gemini 4 Neon · high",
      ].join("\n"),
    )

    const fakeAgy = path.join(dir, "fake-agy")
    await writeFile(
      fakeAgy,
      [
        "#!/usr/bin/env bash",
        'if [ "$1" = "usage" ]; then',
        '  printf "Gemini Models\tWeekly Limit Remaining\t64%%\t2026-12-13T00:17:05Z\n"',
        '  printf "Gemini Models\tFive Hour Limit Remaining\t98%%\t2026-12-08T11:23:32Z\n"',
        '  printf "Claude and GPT models\tWeekly Limit Remaining\t24%%\t2026-12-10T02:32:08Z\n"',
        '  printf "Claude and GPT models\tFive Hour Limit Remaining\t100%%\t1970-01-01T00:00:00Z\n"',
        "  exit 0",
        "fi",
        "exit 1",
      ].join("\n"),
      "utf8",
    )
    await chmod(fakeAgy, 0o755)

    const bridge = MttyBridge.make({ cli: cliPath, scrollbackDir, agyCli: fakeAgy })
    const output = await bridge.runCommand?.("pane1", "/usage")

    expect(output?.busy).toBeUndefined()
    expect(output?.agent.id).toBe("agy")
    expect(output?.rawText).toContain("Gemini Models\tWeekly Limit Remaining\t64%")
    // Must not send any keystrokes or Escape to the live pane.
    expect(sentDataPayloads(await readCalls())).toEqual([])
  })

  test("runCommand does not send Escape blindly when no modal dismiss hint appeared", async () => {
    const { dir, cliPath, readCalls } = await createFakeCli({ screenText: "" })
    const scrollbackDir = path.join(dir, "scrollback")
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
    await bridge.runCommand?.("pane1", "/context")

    const payloads = sentDataPayloads(await readCalls())
    expect(payloads).not.toContain("\x1b")
  })

  test("parseAgyTranscript tracks pending ask_question and clears it when answered or skipped", () => {
    const askLine = JSON.stringify({
      step_index: 42,
      type: "PLANNER_RESPONSE",
      status: "DONE",
      created_at: "2026-12-08T15:00:00.000Z",
      tool_calls: [
        {
          name: "ask_question",
          args: {
            questions: JSON.stringify([
              {
                question: "测试弹窗是否可见？",
                is_multi_select: false,
                options: ["看到了弹窗", "没看到弹窗"],
              },
            ]),
          },
        },
      ],
    })
    const pending = MttyBridge.parseAgyTranscript(askLine)
    expect(pending.pendingQuestion).toEqual({
      id: "agy_q_42",
      step: 42,
      questions: [
        {
          question: "测试弹窗是否可见？",
          multiSelect: false,
          custom: true,
          options: [{ label: "看到了弹窗" }, { label: "没看到弹窗" }],
        },
      ],
    })

    const answeredLine = JSON.stringify({
      step_index: 43,
      type: "GENERIC",
      status: "DONE",
      content: "Q1: 测试弹窗是否可见？\nA1: 看到了弹窗",
    })
    const afterAnswer = MttyBridge.parseAgyTranscript([askLine, answeredLine].join("\n"))
    expect(afterAnswer.pendingQuestion).toBeUndefined()

    const skippedLine = JSON.stringify({
      step_index: 43,
      type: "GENERIC",
      status: "DONE",
      content: "Q1: 测试弹窗是否可见？\nA1: User Skipped",
    })
    const afterSkip = MttyBridge.parseAgyTranscript([askLine, skippedLine].join("\n"))
    expect(afterSkip.pendingQuestion).toBeUndefined()
  })

  test("extractMiaoSessionIDFromScreen detects miao --session commands in terminal scrollback", () => {
    const raw =
      "miao --session ses_1a2dbb711d36b93b085d933a\r\n" +
      "(base) \x1b[0;1;32mdingzg@host\x1b[0m:\x1b[0;1;34m~/.local/bin\x1b[0m$ miao --session ses_1a2dbb711d36b93b085d933a\r\n"
    expect(MttyBridge.extractMiaoSessionIDFromScreen(raw)).toBe("ses_1a2dbb711d36b93b085d933a")
    expect(MttyBridge.extractMiaoSessionIDFromScreen("ls -la\n")).toBeUndefined()
  })

  test("closePane invokes mtty-cli pane close with the target pane ID", async () => {
    const { dir, cliPath, readCalls } = await createFakeCli()
    const bridge = MttyBridge.make({ cli: cliPath, scrollbackDir: path.join(dir, "scrollback") })
    await bridge.closePane?.("pane2")

    const calls = await readCalls()
    expect(calls).toContainEqual(["pane", "close", "--pane", "pane2"])
  })

  test("createPane falls back to legacy agent resume when pane new is unsupported", async () => {
    const dir = await mkdtemp(path.join(os.tmpdir(), "mtty-bridge-legacy-create-"))
    tempDirs.push(dir)
    const logFile = path.join(dir, "calls.jsonl")
    const flagFile = path.join(dir, "created.flag")
    const cliPath = path.join(dir, "fake-legacy-mtty-cli")
    const script = `#!/usr/bin/env bash
set -euo pipefail
python3 - "$@" <<'PY'
import json, os, sys
args = sys.argv[1:]
with open(${JSON.stringify(logFile)}, "a", encoding="utf-8") as f:
    f.write(json.dumps(args) + "\\n")
if len(args) >= 2 and args[0] == "pane" and args[1] == "new":
    sys.exit(1)
elif len(args) >= 2 and args[0] == "agent" and args[1] == "resume":
    open(${JSON.stringify(flagFile)}, "w").write("1")
    print(json.dumps({"ok": True}))
elif len(args) >= 2 and args[0] == "pane" and args[1] == "list":
    panes = [{"id": "pane1", "kind": "terminal", "title": "shell 1"}]
    if os.path.exists(${JSON.stringify(flagFile)}):
        panes.append({"id": "pane2", "kind": "terminal", "title": "shell 2"})
    print(json.dumps({"panes": panes}))
else:
    print(json.dumps({"ok": True}))
PY
`
    await writeFile(cliPath, script, "utf8")
    await chmod(cliPath, 0o755)

    const bridge = MttyBridge.make({ cli: cliPath, scrollbackDir: path.join(dir, "scrollback") })
    const pane = await bridge.createPane?.("/home/dingzg/.local/bin")
    expect(pane).toEqual({
      sessionID: "mtty:pane2",
      paneID: "pane2",
      title: "[终端] shell 2",
      rawTitle: "shell 2",
    })

    const raw = await readFile(logFile, "utf8")
    const calls = raw
      .split("\n")
      .filter(Boolean)
      .map((line) => JSON.parse(line) as string[])
    expect(calls.some((c) => c[0] === "pane" && c[1] === "new")).toBe(true)
    expect(calls.some((c) => c[0] === "state" && c.includes("--cwd") && c.includes("/home/dingzg/.local/bin"))).toBe(true)
    expect(calls.some((c) => c[0] === "agent" && c[1] === "resume")).toBe(true)
    expect(calls.some((c) => c[0] === "pane" && c[1] === "send" && c.includes("pane2") && c.includes("\x03"))).toBe(true)
    expect(calls.some((c) => c[0] === "pane" && c[1] === "send" && c.includes("pane2") && c.includes("clear\r"))).toBe(true)
  })
})

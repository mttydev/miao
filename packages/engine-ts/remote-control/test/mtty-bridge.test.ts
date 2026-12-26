import { afterEach, describe, expect, test } from "bun:test"
import { chmod, mkdir, mkdtemp, readFile, rm, utimes, writeFile } from "node:fs/promises"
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
  const cliPath = path.join(dir, "fake-mtty-cli.ts")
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
      screenText: ["agy --dangerously-skip-permissions", "└ Models & Quota", "  esc Close"].join("\n"),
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
    expect(calls.some((c) => c[0] === "state" && c.includes("--cwd") && c.includes("/home/dingzg/.local/bin"))).toBe(
      true,
    )
    expect(calls.some((c) => c[0] === "agent" && c[1] === "resume")).toBe(true)
    expect(calls.some((c) => c[0] === "pane" && c[1] === "send" && c.includes("pane2") && c.includes("\x03"))).toBe(
      true,
    )
    expect(calls.some((c) => c[0] === "pane" && c[1] === "send" && c.includes("pane2") && c.includes("clear\r"))).toBe(
      true,
    )
  })

  test("detectTerminalScreenQuestion recognizes agy, claude, codex, and gemini trust folder prompts", () => {
    const agyScreen = [
      "╭─────────────────────────────────────────────╮",
      "│  Trust this folder?                         │",
      "│                                             │",
      "│  /home/dingzg/workspace/new-project         │",
      "│                                             │",
      "│  > Yes, I trust this folder                 │",
      "│    No, exit                                 │",
      "│  Enter to confirm · Esc to cancel           │",
      "╰─────────────────────────────────────────────╯",
    ].join("\n")
    const agyDetected = MttyBridge.detectTerminalScreenQuestion(agyScreen, "pane1")
    expect(agyDetected?.selectedIndex).toBe(0)
    expect(agyDetected?.request.id.startsWith("term_trust_")).toBe(true)
    expect(agyDetected?.request.questions[0]).toEqual({
      header: "工作区信任确认",
      question: "是否信任此文件夹？\n/home/dingzg/workspace/new-project",
      multiSelect: false,
      custom: false,
      options: [{ label: "Yes, I trust this folder" }, { label: "No, exit" }],
    })

    const claudeScreen = [
      "Do you trust the files in this folder?",
      "",
      "C:\\Users\\ding\\demo",
      "",
      "❯ 1. Yes, proceed",
      "  2. No, exit",
    ].join("\n")
    const claudeDetected = MttyBridge.detectTerminalScreenQuestion(claudeScreen, "pane2")
    expect(claudeDetected?.selectedIndex).toBe(0)
    expect(claudeDetected?.request.questions[0]?.question).toBe("是否信任此文件夹？\nC:\\Users\\ding\\demo")
    expect(claudeDetected?.request.questions[0]?.options.map((o) => o.label)).toEqual(["Yes, proceed", "No, exit"])

    const codexScreen = [
      "You are in /home/dingzg/app",
      "Do you trust the contents of this directory?",
      "  1. Yes, allow Codex to work in this folder without asking for approval",
      "❯ 2. Require approval of edits and commands",
    ].join("\n")
    const codexDetected = MttyBridge.detectTerminalScreenQuestion(codexScreen, "pane3")
    expect(codexDetected?.selectedIndex).toBe(1)
    expect(codexDetected?.request.questions[0]?.options.map((o) => o.label)).toEqual([
      "Yes, allow Codex to work in this folder without asking for approval",
      "Require approval of edits and commands",
    ])

    const geminiScreen = [
      "Do you trust this folder?",
      "❯ 1. Trust folder",
      "  2. Trust parent folder",
      "  3. Don't trust",
    ].join("\n")
    const geminiDetected = MttyBridge.detectTerminalScreenQuestion(geminiScreen, "pane4")
    expect(geminiDetected?.request.questions[0]?.options.map((o) => o.label)).toEqual([
      "Trust folder",
      "Trust parent folder",
      "Don't trust",
    ])

    // Must not trigger when sitting back at a bare shell prompt.
    const exitedScreen = [
      "Trust this folder?",
      "1. Yes, I trust this folder",
      "2. No, exit",
      "(base) dingzg@xx03:~/workspace$ ",
    ].join("\n")
    expect(MttyBridge.detectTerminalScreenQuestion(exitedScreen, "pane1")).toBeUndefined()
  })

  test("listQuestions and replyQuestion surface terminal trust dialogs and send arrow/Enter keys", async () => {
    const trustScreen = ["Trust this folder?", "/home/dingzg/project", "> Yes, I trust this folder", "  No, exit"].join(
      "\n",
    )
    const { dir, cliPath, readCalls } = await createFakeCli({ screenText: trustScreen })
    const bridge = MttyBridge.make({ cli: cliPath, scrollbackDir: path.join(dir, "scrollback") })

    const questions = await bridge.listQuestions?.("pane1")
    expect(questions?.length).toBe(1)
    const req = questions![0]!
    expect(req.id.startsWith("term_trust_")).toBe(true)

    await bridge.replyQuestion?.("pane1", {
      requestID: req.id,
      answers: [["Yes, I trust this folder"]],
    })
    expect(sentDataPayloads(await readCalls())).toEqual(["\r"])

    await bridge.replyQuestion?.("pane1", {
      requestID: req.id,
      answers: [["No, exit"]],
    })
    expect(sentDataPayloads(await readCalls())).toEqual(["\r", "\x1b[B", "\r"])
  })

  test("readScreen and listQuestions read alt and main screen buffers from pane.host.json when pane screen hides alt screen", async () => {
    const { dir, cliPath } = await createFakeCli({ screenText: "dingzg@host:~$ agy\n" })
    const scrollbackDir = path.join(dir, "scrollback")
    await Bun.write(
      path.join(scrollbackDir, "pane1.host.json"),
      JSON.stringify({
        state: {
          history: [],
          main: { rows: [[{ text: "dingzg@host:~$ agy" }]] },
          alt: {
            rows: [
              [{ text: "Accessing workspace:" }],
              [{ text: "/home/dingzg" }],
              [{ text: "Do you trust the contents of this project?" }],
              [{ text: "Antigravity CLI requires permission to read, edit, and execute files here." }],
              [{ text: "> Yes, I trust this folder" }],
              [{ text: "  No, exit" }],
              [{ text: "  ↑/↓ Navigate · enter Confirm" }],
            ],
          },
        },
      }),
    )

    const bridge = MttyBridge.make({ cli: cliPath, scrollbackDir })
    const screen = await bridge.readScreen("pane1")
    expect(screen.text).toContain("Do you trust the contents of this project?")
    expect(screen.text).toContain("Yes, I trust this folder")

    const questions = await bridge.listQuestions?.("pane1")
    expect(questions?.length).toBe(1)
    expect(questions?.[0]?.questions[0]?.question).toBe("是否信任此文件夹？\n/home/dingzg")
    expect(questions?.[0]?.questions[0]?.options.map((o) => o.label)).toEqual(["Yes, I trust this folder", "No, exit"])

    // When alt is null, main screen errors (e.g. command not found) are returned directly.
    const mainOnly = MttyBridge.extractHostSnapshotScreen({
      state: {
        history: [[{ text: "dingzg@host:~$ badcmd" }]],
        main: {
          rows: [[{ text: "bash: badcmd: command not found" }], [{ text: "dingzg@host:~$" }]],
        },
        alt: null,
      },
    })
    expect(mainOnly).toEqual({
      isAlt: false,
      text: "dingzg@host:~$ badcmd\nbash: badcmd: command not found\ndingzg@host:~$",
    })

    // Skip WIDE_CHAR_SPACER cells so CJK text is not split by extra spaces and still matches agy transcripts.
    const cjkSnapshot = MttyBridge.extractHostSnapshotScreen({
      state: {
        history: [],
        main: {
          rows: [
            [
              { text: "同", cell: { flags: "WIDE_CHAR" } },
              { text: " ", cell: { flags: "WIDE_CHAR_SPACER" } },
              { text: "步", cell: { flags: "WIDE_CHAR" } },
              { text: " ", cell: { flags: "WIDE_CHAR_SPACER" } },
              { text: "汇", cell: { flags: "WIDE_CHAR" } },
              { text: " ", cell: { flags: "WIDE_CHAR_SPACER" } },
              { text: "报", cell: { flags: "WIDE_CHAR" } },
              { text: " ", cell: { flags: "WIDE_CHAR_SPACER" } },
              { text: "mtty", cell: { flags: "" } },
            ],
          ],
        },
        alt: null,
      },
    })
    expect(cjkSnapshot).toEqual({
      isAlt: false,
      text: "同步汇报mtty",
    })
  })

  test("detectTerminalScreenQuestion recognizes agy multi-line Bash permission prompts and claude/codex prompts", () => {
    const agyBashPrompt = [
      "Command",
      "──────────────────────────────────────────────────────────────────────────",
      "",
      "Requesting permission for:",
      "   curl -sS -X POST \\",
      '     "http://$ANTIGRAVITY_LS_ADDRESS/product.v1.ConversationService/ListConversations"',
      '     -H "Content-Type: application/json"',
      "",
      "Run this command?",
      "> 1. Yes, run command",
      "  2. Yes, and always allow in this conversation for commands that start",
      "with 'curl -sS -X POST'",
      "  3. Yes, and always allow for commands that start with 'curl -sS -X POST'",
      "(Persist to settings.json)",
      "  4. No, cancel",
      "",
      "  ↑/↓ Navigate · tab Amend · ctrl+g edit/expand command",
      "esc to cancel                                         Gemini 4 Neon · high",
    ].join("\n")

    const detected = MttyBridge.detectTerminalScreenQuestion(agyBashPrompt, "pane5")
    expect(detected).toBeDefined()
    expect(detected?.selectedIndex).toBe(0)
    expect(detected?.request.id.startsWith("term_perm_")).toBe(true)
    expect(detected?.request.questions[0]?.header).toBe("命令权限确认")
    expect(detected?.request.questions[0]?.question).toContain("Run this command?")
    expect(detected?.request.questions[0]?.question).toContain("curl -sS -X POST")
    expect(detected?.request.questions[0]?.options.map((o) => o.label)).toEqual([
      "Yes, run command",
      "Yes, and always allow in this conversation for commands that start with 'curl -sS -X POST'",
      "Yes, and always allow for commands that start with 'curl -sS -X POST' (Persist to settings.json)",
      "No, cancel",
    ])

    const claudePrompt = [
      "Bash(git status)",
      "Do you want to proceed?",
      "❯ 1. Yes",
      "  2. Yes, and don't ask again for git commands",
      "  3. No, and tell Claude what to do differently",
      "Esc to cancel",
    ].join("\n")

    const claudeDetected = MttyBridge.detectTerminalScreenQuestion(claudePrompt, "pane2")
    expect(claudeDetected).toBeDefined()
    expect(claudeDetected?.request.id.startsWith("term_perm_")).toBe(true)
    expect(claudeDetected?.request.questions[0]?.options.map((o) => o.label)).toEqual([
      "Yes",
      "Yes, and don't ask again for git commands",
      "No, and tell Claude what to do differently",
    ])
  })

  test("listQuestions, replyQuestion, and readTranscript surface and answer terminal Bash permission prompts", async () => {
    const dir = await mkdtemp(path.join(os.tmpdir(), "mtty-perm-reply-"))
    tempDirs.push(dir)
    const logPath = path.join(dir, "sent.log")
    const agyRoot = path.join(dir, "agy")
    const convDir = path.join(agyRoot, "brain", "conv-perm-1234", ".system_generated", "logs")
    await mkdir(convDir, { recursive: true })
    await writeFile(
      path.join(convDir, "transcript.jsonl"),
      [
        JSON.stringify({
          step_index: 1,
          source: "USER_EXPLICIT",
          type: "USER_INPUT",
          status: "DONE",
          created_at: "2026-12-11T01:38:45Z",
          content: "<USER_REQUEST>\nCheck whether the previous page is still alive\n</USER_REQUEST>",
        }),
      ].join("\n") + "\n",
    )

    const screenText = [
      "Check whether the previous page is still alive",
      "Requesting permission for:",
      "   tmux list-panes -a",
      "Run this command?",
      "> 1. Yes, run command",
      "  2. Yes, and always allow in this conversation",
      "  3. No, cancel",
      "esc to cancel   Gemini 4 Neon · high",
    ].join("\n")

    const cliPath = path.join(dir, "fake-mtty-cli")
    await writeFile(
      cliPath,
      `#!/usr/bin/env bash
set -euo pipefail
python3 - "$@" <<'PY'
import json, sys
args = sys.argv[1:]
if args[:2] == ["pane", "list"]:
    print(json.dumps({"panes": [{"id": "pane5", "kind": "terminal", "title": "user@host: ~"}]}))
elif args[:2] == ["agent", "sessions"]:
    print(json.dumps({"sessions": []}))
elif args[:2] == ["pane", "screen"]:
    print(json.dumps({"text": ${JSON.stringify(screenText)}}))
elif args[:2] == ["pane", "send"]:
    data = args[args.index("--data") + 1] if "--data" in args else ""
    with open(${JSON.stringify(logPath)}, "a", encoding="utf-8") as f:
        f.write(json.dumps(data) + "\\n")
    print(json.dumps({"ok": True}))
PY
`,
    )
    await chmod(cliPath, 0o755)

    const bridge = MttyBridge.make({ cli: cliPath, agyRoot })
    const panes = await bridge.listPanes()
    expect(panes.length).toBe(1)
    const snapshot = await bridge.readTranscript?.(panes[0]!)
    expect(snapshot?.pendingQuestion?.id.startsWith("term_perm_")).toBe(true)
    expect(snapshot?.activity).toBeUndefined()

    const questions = await bridge.listQuestions?.("pane5")
    expect(questions?.length).toBe(1)
    await bridge.replyQuestion?.("pane5", {
      requestID: questions![0]!.id,
      answers: [["Yes, and always allow in this conversation"]],
    })
    const sent = (await readFile(logPath, "utf8"))
      .trim()
      .split("\n")
      .map((line) => JSON.parse(line))
    expect(sent).toEqual(["\x1b[B", "\r"])
  })

  test("switchAgent relaunches agy with --dangerously-skip-permissions and switches back to --mode auto", async () => {
    const dir = await mkdtemp(path.join(os.tmpdir(), "mtty-skip-mode-"))
    tempDirs.push(dir)
    const logPath = path.join(dir, "sent.log")
    const statePath = path.join(dir, "screen.txt")
    const agyRoot = path.join(dir, "agy")
    const convID = "4fcf4967-e458-4624-8dc6-e7f9018a9d2b"
    const convDir = path.join(agyRoot, "brain", convID, ".system_generated", "logs")
    await mkdir(convDir, { recursive: true })
    await writeFile(
      path.join(convDir, "transcript.jsonl"),
      [
        JSON.stringify({
          step_index: 1,
          source: "USER_EXPLICIT",
          type: "USER_INPUT",
          status: "DONE",
          created_at: "2026-12-11T01:38:45Z",
          content: "<USER_REQUEST>\nCheck whether the previous page is still alive\n</USER_REQUEST>",
        }),
      ].join("\n") + "\n",
    )

    await writeFile(
      statePath,
      [
        "Check whether the previous page is still alive",
        "Requesting permission for:",
        "   tmux list-panes -a",
        "Run this command?",
        "> 1. Yes, run command",
        "  2. No, cancel",
        "esc to cancel   Gemini 4 Neon · high",
      ].join("\n"),
    )

    const cliPath = path.join(dir, "fake-mtty-cli")
    await writeFile(
      cliPath,
      `#!/usr/bin/env bash
set -euo pipefail
python3 - "$@" <<'PY'
import json, sys
args = sys.argv[1:]
state_path = ${JSON.stringify(statePath)}
log_path = ${JSON.stringify(logPath)}
if args[:2] == ["pane", "list"]:
    print(json.dumps({"panes": [{"id": "pane5", "kind": "terminal", "title": "user@host: ~"}]}))
elif args[:2] == ["agent", "sessions"]:
    print(json.dumps({"sessions": []}))
elif args[:2] == ["state", "list"]:
    print(json.dumps({"states": []}))
elif args[:2] == ["pane", "screen"]:
    print(json.dumps({"text": open(state_path, encoding="utf-8").read()}))
elif args[:2] == ["pane", "send"]:
    data = args[args.index("--data") + 1] if "--data" in args else ""
    with open(log_path, "a", encoding="utf-8") as f:
        f.write(json.dumps(data) + "\\n")
    if data == "/exit":
        open(state_path, "w", encoding="utf-8").write("user@host:~$ ")
    elif data.startswith("agy "):
        open(state_path, "w", encoding="utf-8").write("Check whether the previous page is still alive\\n> \\n? for shortcuts   Gemini 4 Neon · high")
    print(json.dumps({"ok": True}))
PY
`,
    )
    await chmod(cliPath, 0o755)

    const bridge = MttyBridge.make({
      cli: cliPath,
      agyRoot,
      detectPaneSkipPermissions: async () => false,
    })

    await bridge.switchAgent?.("pane5", "skip-permissions")
    const selAfterSkip = await bridge.getSelection?.("pane5")
    expect(selAfterSkip?.current?.agent).toBe("skip-permissions")

    await bridge.switchAgent?.("pane5", "auto")
    const selAfterAuto = await bridge.getSelection?.("pane5")
    expect(selAfterAuto?.current?.agent).not.toBe("skip-permissions")

    const sent = (await readFile(logPath, "utf8"))
      .trim()
      .split("\n")
      .map((line) => JSON.parse(line))
    expect(sent).toContain("\x1b")
    expect(sent).toContain("/exit")
    expect(sent).toContain(`agy --dangerously-skip-permissions --resume ${convID}`)
    expect(sent).toContain(`agy --mode auto --resume ${convID}`)
  })

  test("parseAgyTranscript preserves live activity when PLANNER_RESPONSE includes both interim text and tool calls", () => {
    const jsonl = [
      JSON.stringify({
        step_index: 10,
        source: "USER_EXPLICIT",
        type: "USER_INPUT",
        status: "DONE",
        created_at: "2026-12-11T05:00:00Z",
        content: "<USER_REQUEST>\n查一下日志\n</USER_REQUEST>",
      }),
      JSON.stringify({
        step_index: 11,
        type: "PLANNER_RESPONSE",
        status: "DONE",
        created_at: "2026-12-11T05:00:02Z",
        content: "收到，我先查一下主机日志。",
        tool_calls: [
          { name: "update_steps", args: {} },
          { name: "run_command", args: { toolSummary: '"Check host logs"' } },
        ],
      }),
    ].join("\n")

    const parsed = MttyBridge.parseAgyTranscript(jsonl)
    expect(parsed.turns.length).toBe(2)
    expect(parsed.turns[1]?.text).toBe("收到，我先查一下主机日志。")
    expect(parsed.activity).toBe("正在执行：Check host logs")
    expect(parsed.activityStep).toBe(11)

    const withSystemWakeup = [
      jsonl,
      JSON.stringify({
        step_index: 12,
        type: "SYSTEM_MESSAGE",
        status: "DONE",
        created_at: "2026-12-11T05:00:05Z",
        content: 'Task id "task-1" finished with result: ok',
      }),
    ].join("\n")
    const afterWakeup = MttyBridge.parseAgyTranscript(withSystemWakeup)
    expect(afterWakeup.activity).toBe("正在处理后台结果…")
    expect(afterWakeup.activityStep).toBe(12)

    const completed = [
      withSystemWakeup,
      JSON.stringify({
        step_index: 13,
        type: "PLANNER_RESPONSE",
        status: "DONE",
        created_at: "2026-12-11T05:00:08Z",
        content: "日志正常，没有异常。",
      }),
    ].join("\n")
    const afterFinal = MttyBridge.parseAgyTranscript(completed)
    expect(afterFinal.activity).toBeUndefined()
    expect(afterFinal.activityStep).toBeUndefined()
    expect(afterFinal.settled).toBe(true)
  })

  test("readTranscript ignores stale spinner/esc-to-cancel screen snapshot once agy transcript has settled", async () => {
    const staleScreen = [
      "win上的agy的内容你能看到吗",
      "我看不到——我现在运行在这台 Linux 电脑上。",
      "⣟ Running command...",
      "esc to cancel                                         Gemini 4 Neon · high",
    ].join("\n")
    const { dir, cliPath } = await createFakeCli({ screenText: staleScreen })
    const agyRoot = path.join(dir, "agy-root")
    const convID = "conv-settled-stale-screen"
    const logDir = path.join(agyRoot, "brain", convID, ".system_generated", "logs")
    await mkdir(logDir, { recursive: true })
    await Bun.write(
      path.join(logDir, "transcript.jsonl"),
      [
        JSON.stringify({
          step_index: 1,
          type: "USER_INPUT",
          source: "USER_EXPLICIT",
          status: "DONE",
          created_at: "2026-12-14T00:58:20Z",
          content: "<USER_REQUEST>\nwin上的agy的内容你能看到吗\n</USER_REQUEST>",
        }),
        JSON.stringify({
          step_index: 2,
          type: "PLANNER_RESPONSE",
          status: "DONE",
          created_at: "2026-12-14T00:58:23Z",
          content: "我看不到——我现在运行在这台 Linux 电脑上。",
        }),
      ].join("\n"),
    )

    const bridge = MttyBridge.make({ cli: cliPath, scrollbackDir: path.join(dir, "scrollback"), agyRoot })
    const snapshot = await bridge.readTranscript?.({
      sessionID: "mtty:pane1",
      paneID: "pane1",
      title: "agy",
      rawTitle: "agy",
    })
    expect(snapshot?.turns.length).toBe(2)
    expect(snapshot?.activity).toBeUndefined()
    expect(snapshot?.activityStep).toBeUndefined()
  })

  test("replyQuestion suppresses stale terminal permission prompt that lingers in scrollback", async () => {
    const stalePermissionScreen = [
      "Requesting permission for:",
      '   curl -sS -X POST "http://127.0.0.1/test"',
      "Run this command?",
      "> 1. Yes, run command",
      "  2. No, cancel",
      "esc to cancel   Gemini 4 Neon · high",
    ].join("\n")
    const { dir, cliPath } = await createFakeCli({ screenText: stalePermissionScreen })
    const bridge = MttyBridge.make({ cli: cliPath, scrollbackDir: path.join(dir, "scrollback") })

    const before = await bridge.listQuestions?.("pane1")
    expect(before?.length).toBe(1)
    const requestID = before![0]!.id
    expect(requestID.startsWith("term_perm_")).toBe(true)

    await bridge.replyQuestion?.("pane1", {
      requestID,
      answers: [["Yes, run command"]],
    })

    // Even if the terminal screen still displays the old permission lines above new output,
    // the answered request ID must not re-appear as a pending question.
    const after = await bridge.listQuestions?.("pane1")
    expect(after).toEqual([])
  })

  test("detects agy /resume Conversations picker and clears /compact activity on CHECKPOINT", async () => {
    const resumeScreen = [
      "   CLI    Other   (tab to cycle)",
      "",
      "  Conversations",
      "  Type to search conversations...  (type title:<query> to filter by title)",
      "> Greeting And Hello                              5204 steps      just now",
      "  测试                                              10 steps        Dec 15",
      "  [CURRENT] Resume Memory Check                     17 steps        Dec 12",
      "",
      "Keyboard: enter Select  f2 Rename  f4 Delete  tab Switch Tab",
      "  esc Go back / Clear search",
      "",
      "                                                      Gemini 4 Neon · high",
    ].join("\n")

    const detected = MttyBridge.detectTerminalScreenQuestion(resumeScreen, "pane5")
    expect(detected).toBeDefined()
    expect(detected?.selectedIndex).toBe(0)
    expect(detected?.request.id.startsWith("term_picker_")).toBe(true)
    expect(detected?.request.questions[0]?.options).toEqual([
      { label: "Greeting And Hello", description: "5204 steps · just now" },
      { label: "测试", description: "10 steps · Dec 15" },
      { label: "[CURRENT] Resume Memory Check", description: "17 steps · Dec 12" },
    ])

    const { dir, cliPath, readCalls } = await createFakeCli({ screenText: resumeScreen })
    const bridge = MttyBridge.make({ cli: cliPath, scrollbackDir: path.join(dir, "scrollback") })
    await bridge.replyQuestion?.("pane5", {
      requestID: detected!.request.id,
      answers: [["[CURRENT] Resume Memory Check"]],
    })
    expect(sentDataPayloads(await readCalls())).toEqual(["\x1b[B", "\x1b[B", "\r"])

    // Completed CHECKPOINT from /compact must settle transcript activity
    const compacted = MttyBridge.parseAgyTranscript(
      [
        JSON.stringify({
          step_index: 15,
          source: "USER_EXPLICIT",
          type: "USER_INPUT",
          status: "DONE",
          created_at: "2026-12-22T02:36:19Z",
          content: "<USER_REQUEST>\n/compact\n</USER_REQUEST>",
        }),
        JSON.stringify({
          step_index: 16,
          source: "SYSTEM",
          type: "CHECKPOINT",
          status: "DONE",
          created_at: "2026-12-22T02:36:35Z",
          content: "# Resuming from a compaction",
        }),
      ].join("\n"),
    )
    expect(compacted.settled).toBe(true)
    expect(compacted.activity).toBeUndefined()
  })

  test("sendPrompt does not send Escape when agy is running with 'esc to cancel' footer", async () => {
    const runningScreen = [
      "● Ran (tmux list-panes ...)",
      "⣻  Thinking... 4s",
      "──────────────────────────────────────────────────────────────────────────",
      ">",
      "──────────────────────────────────────────────────────────────────────────",
      "esc to cancel                    Gemini 4 Neon · high · 1 task(s) · /tasks",
    ].join("\n")
    const { dir, cliPath, readCalls } = await createFakeCli({ screenText: runningScreen })
    const bridge = MttyBridge.make({ cli: cliPath, scrollbackDir: path.join(dir, "scrollback") })

    await bridge.sendPrompt("pane1", "还有shell3也卡住了")
    expect(sentDataPayloads(await readCalls())).toEqual(["还有shell3也卡住了", "\r"])
  })

  test("detects permission prompt even when wrapped bash command mentions /.gemini path", () => {
    const screen = [
      "Requesting permission for:",
      "   ls -la /home/dingzg/.gemini /home/dingzg/data",
      "Run this command?",
      "> 1. Yes, run command",
      "  2. Yes, and always allow in this conversation for commands that start",
      "with 'ls -la /home/dingzg/.gemini /home/dingzg/data /home/dingzg/Desktop",
      "/home/dingzg/...'",
      "  3. Yes, and always allow for commands that start with 'ls -la",
      "/home/dingzg/.gemini /home/dingzg/data /home/dingzg/Desktop",
      "/home/dingzg/...' (Persist to settings.json)",
      "  4. No, cancel",
      "  ↑/↓ Navigate · tab Amend · ctrl+g edit/expand command",
      "esc to cancel                                         Gemini 4 Neon · high",
    ].join("\n")
    const detected = MttyBridge.detectTerminalScreenQuestion(screen, "pane6")
    expect(detected).toBeDefined()
    expect(detected?.request.id.startsWith("term_perm_")).toBe(true)
    expect(detected?.request.questions[0]?.options.length).toBe(4)
    expect(detected?.request.questions[0]?.options[3]?.label).toBe("No, cancel")
  })

  test("sending /resume while picker is already open keeps it open with a fresh question ID", async () => {
    const resumeScreen = [
      "  Conversations",
      "  Type to search conversations...",
      "> Greeting And Hello                              5204 steps      just now",
      "  [CURRENT] Resume Memory Check                     17 steps        Dec 12",
      "Keyboard: enter Select  f2 Rename  f4 Delete  tab Switch Tab",
      "  esc Go back / Clear search",
    ].join("\n")
    const { dir, cliPath, readCalls } = await createFakeCli({ screenText: resumeScreen })
    const bridge = MttyBridge.make({ cli: cliPath, scrollbackDir: path.join(dir, "scrollback") })

    const first = await bridge.listQuestions?.("pane1")
    expect(first?.length).toBe(1)
    await bridge.replyQuestion?.("pane1", { requestID: first![0]!.id, reject: true })
    // Suppressed immediately after reply while screen hasn't updated yet
    expect(await bridge.listQuestions?.("pane1")).toEqual([])

    // Re-running /resume while picker is visible must NOT send Escape and must re-expose a fresh ID
    const callsBefore = (await readCalls()).length
    await bridge.sendPrompt("pane1", "/resume")
    const callsAfter = (await readCalls()).slice(callsBefore)
    expect(sentDataPayloads(callsAfter)).toEqual([])

    const reopened = await bridge.listQuestions?.("pane1")
    expect(reopened?.length).toBe(1)
    expect(reopened![0]!.id).not.toBe(first![0]!.id)
  })

  test("readTranscript matches wrapped upload ID instead of hijacking another pane's attachment boilerplate", async () => {
    const screen = [
      "> 能收到文件吗",
      "  [附件已保存到电脑:",
      "  /home/dingzg/.local/share/miao/uploads/up_a690325f61d64fcb964cc8bb0cd28",
      "  979/高等数学(上).pdf]",
      "esc to cancel            Gemini Neon · high",
    ].join("\n")
    const { dir, cliPath } = await createFakeCli({ screenText: screen })
    const agyRoot = path.join(dir, "agy")
    const writeTranscript = async (id: string, entries: Record<string, unknown>[]) => {
      const logDir = path.join(agyRoot, "brain", id, ".system_generated", "logs")
      await mkdir(logDir, { recursive: true })
      await writeFile(path.join(logDir, "transcript.jsonl"), entries.map((e) => JSON.stringify(e)).join("\n"))
    }
    // Older/busier pane1 transcript with multiple `[附件已保存到电脑: /home/dingzg/...` messages
    await writeTranscript("pane1-other-conv", [
      {
        step_index: 1,
        source: "USER_EXPLICIT",
        type: "USER_INPUT",
        status: "DONE",
        content: "<USER_REQUEST>\n图1\n[附件已保存到电脑: /home/dingzg/.local/share/miao/uploads/up_1111111111111111/a.jpg]\n</USER_REQUEST>",
      },
      {
        step_index: 2,
        source: "USER_EXPLICIT",
        type: "USER_INPUT",
        status: "DONE",
        content: "<USER_REQUEST>\n图2\n[附件已保存到电脑: /home/dingzg/.local/share/miao/uploads/up_2222222222222222/b.jpg]\n</USER_REQUEST>",
      },
      {
        step_index: 3,
        source: "USER_EXPLICIT",
        type: "USER_INPUT",
        status: "DONE",
        content: "<USER_REQUEST>\n图3\n[附件已保存到电脑: /home/dingzg/.local/share/miao/uploads/up_3333333333333333/c.jpg]\n</USER_REQUEST>",
      },
    ])
    // Brand-new pane7 transcript with only 1 turn carrying the wrapped upload ID
    await writeTranscript("pane7-target-conv", [
      {
        step_index: 0,
        source: "USER_EXPLICIT",
        type: "USER_INPUT",
        status: "DONE",
        content:
          "<USER_REQUEST>\n能收到文件吗\n[附件已保存到电脑: /home/dingzg/.local/share/miao/uploads/up_a690325f61d64fcb964cc8bb0cd28979/高等数学(上).pdf]\n</USER_REQUEST>",
      },
    ])

    const bridge = MttyBridge.make({ cli: cliPath, scrollbackDir: path.join(dir, "scrollback"), agyRoot })
    const snapshot = await bridge.readTranscript?.({
      sessionID: "mtty:pane7",
      paneID: "pane7",
      title: "[终端] shell 4",
      rawTitle: "shell 4",
    })
    expect(snapshot?.id).toBe("pane7-target-conv")
  })

  test("readTranscript matches long wrapped CJK reply whose top lines scrolled off-screen", async () => {
    const viewportScreen = [
      " ? all keys · alt+[ list",
      "──────────────────────────────────────────────────────────────────────────",
      " ◆ 测试",
      "  已同步放到两个 测试 目录，方便你直接下载到手机：",
      "",
      "  1. gemini任务文件/测试/纽约暗影_第二十四卷_诸神拦婚录.md",
      "  2.",
      "  .gemini/antigravity-cli/brain/1f18f958-33b3-47b0-9d24-a0abe0010971/测",
      "  试/纽约暗影_第二十四卷_诸神拦婚录.md",
      "",
      "  手机下好后随时告诉我第二十五卷的方向（或想删文件），写新卷前我会继续",
      "  先自动删掉第二十四卷文件。",
      "",
      "──────────────────────────────────────────────────────────────────────────",
      ">",
      "──────────────────────────────────────────────────────────────────────────",
      "? for shortcuts                                         Gemini Neon · high",
    ].join("\n")

    const { dir, cliPath } = await createFakeCli({ screenText: viewportScreen })
    const agyRoot = path.join(dir, "agy")
    const convID = "1f18f958-33b3-47b0-9d24-a0abe0010971"
    const logDir = path.join(agyRoot, "brain", convID, ".system_generated", "logs")
    await mkdir(logDir, { recursive: true })
    await writeFile(
      path.join(logDir, "transcript.jsonl"),
      [
        JSON.stringify({
          step_index: 254,
          source: "USER_EXPLICIT",
          type: "USER_INPUT",
          status: "DONE",
          created_at: "2026-12-23T02:27:00Z",
          content: "<USER_REQUEST>\n继续写第二十四卷\n</USER_REQUEST>",
        }),
        JSON.stringify({
          step_index: 255,
          type: "PLANNER_RESPONSE",
          status: "DONE",
          created_at: "2026-12-23T02:49:37Z",
          content: [
            "**第二十四卷《诸神拦婚录》已写完！**",
            "- 第一百一十六章：开篇段落一",
            "- 第一百一十七章：开篇段落二",
            "- 第一百一十八章：开篇段落三",
            "- 第一百一十九章：开篇段落四",
            "",
            "已同步放到两个 `测试` 目录，方便你直接下载到手机：",
            "",
            "1. `gemini任务文件/测试/纽约暗影_第二十四卷_诸神拦婚录.md`",
            "2. `.gemini/antigravity-cli/brain/1f18f958-33b3-47b0-9d24-a0abe0010971/测试/纽约暗影_第二十四卷_诸神拦婚录.md`",
            "",
            "手机下好后随时告诉我第二十五卷的方向（或想删文件），写新卷前我会继续先自动删掉第二十四卷文件。",
          ].join("\n"),
        }),
      ].join("\n"),
    )

    const bridge = MttyBridge.make({ cli: cliPath, scrollbackDir: path.join(dir, "scrollback"), agyRoot })
    const snapshot = await bridge.readTranscript?.({
      sessionID: "mtty:pane6",
      paneID: "pane6",
      title: "[终端] shell 3",
      rawTitle: "shell 3",
    })
    expect(snapshot?.id).toBe(convID)
    expect(snapshot?.turns.length).toBe(2)
    expect(snapshot?.activity).toBeUndefined()
  })

  test("sendPrompt auto-dismisses active agy Agent View overlay with Escape before typing", async () => {
    const agentViewScreen = [
      "◆ Agent View",
      "──────────────────────────────────────────────────────────────────────────",
      "  ◆ 测试  ·  idle",
      "──────────────────────────────────────────────────────────────────────────",
      "? all keys · alt+[ list",
    ].join("\n")
    const { dir, cliPath, readCalls } = await createFakeCli({ screenText: agentViewScreen })
    const bridge = MttyBridge.make({ cli: cliPath, scrollbackDir: path.join(dir, "scrollback") })

    await bridge.sendPrompt("pane6", "开始写第二十五卷")
    expect(sentDataPayloads(await readCalls())).toEqual(["\x1b", "开始写第二十五卷", "\r"])
  })

  test("switchAgent on a brand-new empty agy session relaunches without --continue so old conversations are not hijacked", async () => {
    const dir = await mkdtemp(path.join(os.tmpdir(), "mtty-fresh-skip-"))
    const agyRoot = path.join(dir, "agy")
    const oldConvID = "1f18f958-33b3-47b0-9d24-a0abe0010971"
    const oldLogDir = path.join(agyRoot, "brain", oldConvID, ".system_generated", "logs")
    await mkdir(oldLogDir, { recursive: true })
    await writeFile(
      path.join(oldLogDir, "transcript.jsonl"),
      [
        JSON.stringify({
          step_index: 1,
          source: "USER_EXPLICIT",
          type: "USER_INPUT",
          status: "DONE",
          content: "<USER_REQUEST>\nRename conversation title\n</USER_REQUEST>",
        }),
        JSON.stringify({
          step_index: 2,
          type: "PLANNER_RESPONSE",
          status: "DONE",
          content: "Renamed conversation.",
        }),
      ].join("\n"),
    )

    const freshScreen = [
      "(base) dingzg@host:~$ agy",
      "",
      "      ▄▀▀▄        Antigravity CLI 1.6.3",
      "     ▀▀▀▀▀▀       user@example.com (Google AI Ultra)",
      "    ▀▀▀▀▀▀▀▀      Gemini Neon (High)",
      "   ▄▀▀    ▀▀▄     ~",
      "  ▄▀▀      ▀▀▄",
      "",
      "──────────────────────────────────────────────────────────────────────────",
      ">",
      "──────────────────────────────────────────────────────────────────────────",
      "? for shortcuts                                         Gemini Neon · high",
    ].join("\n")

    const statePath = path.join(dir, "screen.txt")
    const logPath = path.join(dir, "calls.jsonl")
    await writeFile(statePath, freshScreen)
    const cliPath = path.join(dir, "fake-mtty-cli")
    await writeFile(
      cliPath,
      `#!/usr/bin/env bash
set -euo pipefail
python3 - "$@" <<'PY'
import json, sys
args = sys.argv[1:]
state_path = ${JSON.stringify(statePath)}
log_path = ${JSON.stringify(logPath)}
if args[:2] == ["pane", "list"]:
    print(json.dumps({"panes": [{"id": "pane8", "kind": "terminal", "title": "shell 5"}]}))
elif args[:2] == ["agent", "sessions"]:
    print(json.dumps({"sessions": []}))
elif args[:2] == ["state", "list"]:
    print(json.dumps({"states": []}))
elif args[:2] == ["pane", "screen"]:
    print(json.dumps({"text": open(state_path, encoding="utf-8").read()}))
elif args[:2] == ["pane", "send"]:
    data = args[args.index("--data") + 1] if "--data" in args else ""
    with open(log_path, "a", encoding="utf-8") as f:
        f.write(json.dumps(data) + "\\n")
    if data == "/exit":
        open(state_path, "w", encoding="utf-8").write("(base) dingzg@host:~$ ")
    elif data.startswith("agy "):
        open(state_path, "w", encoding="utf-8").write("Antigravity CLI 1.6.3\\n>\\n? for shortcuts")
    print(json.dumps({"ok": True}))
PY
`,
    )
    await chmod(cliPath, 0o755)

    const bridge = MttyBridge.make({
      cli: cliPath,
      agyRoot,
      detectPaneSkipPermissions: async () => false,
    })

    // Brand-new agy session must not hijack an unrelated recent transcript even if title mentions agy
    expect(
      await bridge.readTranscript?.({
        sessionID: "mtty:pane8",
        paneID: "pane8",
        title: "[终端] agy",
        rawTitle: "agy",
      }),
    ).toBeUndefined()

    await bridge.switchAgent?.("pane8", "skip-permissions")
    const sent = (await readFile(logPath, "utf8"))
      .trim()
      .split("\n")
      .map((line) => JSON.parse(line))
    expect(sent).toContain("agy --dangerously-skip-permissions")
    expect(sent.some((cmd: string) => cmd.includes("--continue") || cmd.includes("--resume"))).toBe(false)
  })

  test("matches long wrapped CJK replies and prefers user-renamed agy annotation titles", async () => {
    const screenText = [
      "  明 天 巡 完 早 班 ， 还 是 得 去 街 道 转 角 走 一 趟 。",
      "  总 不 能 真 让 那 个 神 秘 顾 客 把 伞 扣 下 当 抵 债 品 。",
      "  > ",
      "  ? for shortcuts",
    ].join("\n")
    const { dir, cliPath } = await createFakeCli({ screenText })
    const agyRoot = path.join(dir, "agy")
    const convID = "conv-long-cjk-1"
    const logDir = path.join(agyRoot, "brain", convID, ".system_generated", "logs")
    const cacheDir = path.join(agyRoot, "cache")
    await mkdir(logDir, { recursive: true })
    await mkdir(cacheDir, { recursive: true })

    const longBody = [
      ...Array.from({ length: 40 }, (_, i) => `第${i + 1}段开篇内容已经完全滚出了终端的历史缓冲区之外。`),
      "明天巡完早班，还是得去街道转角走一趟。总不能真让那个神秘顾客把伞扣下当抵债品。",
    ].join("\n")

    await Bun.write(
      path.join(logDir, "transcript.jsonl"),
      [
        JSON.stringify({
          step_index: 0,
          type: "USER_INPUT",
          source: "USER_EXPLICIT",
          status: "DONE",
          content: "<USER_REQUEST>\n写一个长段落测试\n</USER_REQUEST>",
        }),
        JSON.stringify({
          step_index: 1,
          type: "PLANNER_RESPONSE",
          status: "DONE",
          content: longBody,
        }),
      ].join("\n"),
    )
    await Bun.write(
      path.join(cacheDir, "conversation_metadata.json"),
      JSON.stringify({ conversations: { [convID]: { summary: { ID: convID, Title: "旧标题" } } } }),
    )
    const annDir = path.join(agyRoot, "annotations")
    await mkdir(annDir, { recursive: true })
    await Bun.write(path.join(annDir, `${convID}.pbtxt`), 'title:"测试"\n')

    const bridge = MttyBridge.make({ cli: cliPath, scrollbackDir: path.join(dir, "scrollback"), agyRoot })
    const snapshot = await bridge.readTranscript?.({
      sessionID: "mtty:pane6",
      paneID: "pane6",
      title: "[终端] shell 3",
      rawTitle: "shell 3",
    })
    expect(snapshot?.id).toBe(convID)
    expect(snapshot?.title).toBe("测试")
    expect(snapshot?.turns.length).toBe(2)
  })

  test("readTranscript skips internal subagent transcripts so older user agy sessions past index 10 still match", async () => {
    const dir = await mkdtemp(path.join(os.tmpdir(), "mtty-subagent-skip-"))
    tempDirs.push(dir)
    const agyRoot = path.join(dir, "agy")
    const userConvID = "4fcf4967-e458-4624-8dc6-e7f9018a9d2b"
    const conversations: Record<string, unknown> = {
      [userConvID]: {
        is_internal: false,
        summary: { ID: userConvID, Title: "Resume Memory Check", Internal: false },
      },
    }

    const writeConv = async (id: string, prompt: string, reply: string, mtimeSec: number) => {
      const logDir = path.join(agyRoot, "brain", id, ".system_generated", "logs")
      await mkdir(logDir, { recursive: true })
      const file = path.join(logDir, "transcript.jsonl")
      await writeFile(
        file,
        [
          JSON.stringify({
            step_index: 1,
            source: "USER_EXPLICIT",
            type: "USER_INPUT",
            status: "DONE",
            content: `<USER_REQUEST>\n${prompt}\n</USER_REQUEST>`,
          }),
          JSON.stringify({
            step_index: 2,
            type: "PLANNER_RESPONSE",
            status: "DONE",
            content: reply,
          }),
        ].join("\n"),
      )
      await utimes(file, mtimeSec, mtimeSec)
    }

    // User conversation is older than 14 newer internal subagent conversations.
    await writeConv(userConvID, "我有没有resume啊 我不确定 但我看到了别的页面的内容 你有记忆吗", "这是新的独立会话，我只有当前对话上下文。", 1_700_000_000)
    for (let i = 0; i < 14; i++) {
      const subID = `00000000-0000-4000-8000-${String(i + 1).padStart(12, "0")}`
      conversations[subID] = { is_internal: true, summary: { ID: subID, Title: "" } }
      await writeConv(subID, `Subagent task ${i}`, `Subagent reply ${i}`, 1_700_001_000 + i * 10)
    }
    await mkdir(path.join(agyRoot, "cache"), { recursive: true })
    await writeFile(path.join(agyRoot, "cache", "conversation_metadata.json"), JSON.stringify({ conversations }))

    const screenText = [
      "Antigravity CLI 1.5.28",
      "> 我有没有resume啊 我不确定 但我看到了别的页面的内容 你有记忆吗",
      "这是新的独立会话，我只有当前对话上下文。",
      "? for shortcuts                                         Gemini 4 Neon · high",
    ].join("\n")
    const { cliPath } = await createFakeCli({ screenText })
    const bridge = MttyBridge.make({ cli: cliPath, agyRoot })

    const snapshot = await bridge.readTranscript?.({
      sessionID: "mtty:pane5",
      paneID: "pane5",
      title: "[终端] dingzg@host: ~",
      rawTitle: "dingzg@host: ~",
    })
    expect(snapshot?.id).toBe(userConvID)
    expect(snapshot?.title).toBe("Resume Memory Check")
    expect(snapshot?.turns.length).toBe(2)
  })

  test("readTranscript scans older user transcript beyond top 40 when its UUID appears on screen", async () => {
    const dir = await mkdtemp(path.join(os.tmpdir(), "mtty-uuid-screen-"))
    tempDirs.push(dir)
    const agyRoot = path.join(dir, "agy")
    const targetID = "9a8b7c6d-1234-4567-89ab-cdef01234567"
    const conversations: Record<string, unknown> = {
      [targetID]: {
        is_internal: false,
        summary: { ID: targetID, Title: "Archived Long Session", Internal: false },
      },
    }

    const writeConv = async (id: string, prompt: string, reply: string, mtimeSec: number) => {
      const logDir = path.join(agyRoot, "brain", id, ".system_generated", "logs")
      await mkdir(logDir, { recursive: true })
      const file = path.join(logDir, "transcript.jsonl")
      await writeFile(
        file,
        [
          JSON.stringify({
            step_index: 1,
            source: "USER_EXPLICIT",
            type: "USER_INPUT",
            status: "DONE",
            content: `<USER_REQUEST>\n${prompt}\n</USER_REQUEST>`,
          }),
          JSON.stringify({
            step_index: 2,
            type: "PLANNER_RESPONSE",
            status: "DONE",
            content: reply,
          }),
        ].join("\n"),
      )
      await utimes(file, mtimeSec, mtimeSec)
    }

    await writeConv(targetID, "检查这个旧对话能不能正确挂载", "可以正常识别并恢复结构化消息。", 1_700_000_000)
    for (let i = 0; i < 45; i++) {
      const newerID = `11111111-1111-4111-8111-${String(i + 1).padStart(12, "0")}`
      conversations[newerID] = { is_internal: false, summary: { ID: newerID, Title: `Newer ${i}`, Internal: false } }
      await writeConv(newerID, `Other prompt ${i}`, `Other reply ${i}`, 1_700_001_000 + i * 10)
    }
    await mkdir(path.join(agyRoot, "cache"), { recursive: true })
    await writeFile(path.join(agyRoot, "cache", "conversation_metadata.json"), JSON.stringify({ conversations }))

    const screenText = [
      `Antigravity CLI 1.5.28 · conversation ${targetID}`,
      "> 检查这个旧对话能不能正确挂载",
      "可以正常识别并恢复结构化消息。",
    ].join("\n")
    const { cliPath } = await createFakeCli({ screenText })
    const bridge = MttyBridge.make({ cli: cliPath, agyRoot })

    const snapshot = await bridge.readTranscript?.({
      sessionID: "mtty:pane5",
      paneID: "pane5",
      title: "[终端] dingzg@host: ~",
      rawTitle: "dingzg@host: ~",
    })
    expect(snapshot?.id).toBe(targetID)
    expect(snapshot?.title).toBe("Archived Long Session")
  })

  test("detectTerminalScreenQuestion and replyQuestion support miao TUI /resume sessions picker (zh & en)", async () => {
    const zhScreen = [
      "  /\\_/\\  MIAO",
      " ( o.o )",
      "  > ^ <",
      "",
      "  miao v0.5.47",
      "  C:\\Windows\\System32",
      "                                    ┌ 会话",
      "▸ miao怎么配置key - 你好，有什么可以帮你的？   C:\\Window",
      "  修复登录态问题 — 已完成测试   C:\\repo\\miao",
      "  enter 打开 · 1-9 固定槽 · / 搜索 · r 重命名 · p 置顶 ·",
      "│ 随便问... “修一个 TODO”",
    ].join("\n")

    const detected = MttyBridge.detectTerminalScreenQuestion(zhScreen, "pane1")
    expect(detected).toBeDefined()
    expect(detected?.selectedIndex).toBe(0)
    expect(detected?.request.id.startsWith("term_picker_")).toBe(true)
    expect(detected?.request.questions[0]?.options).toEqual([
      { label: "miao怎么配置key - 你好，有什么可以帮你的？", description: "C:\\Window" },
      { label: "修复登录态问题 — 已完成测试", description: "C:\\repo\\miao" },
    ])

    const { dir, cliPath, readCalls } = await createFakeCli({ screenText: zhScreen })
    const bridge = MttyBridge.make({ cli: cliPath, scrollbackDir: path.join(dir, "scrollback") })
    const questions = await bridge.listQuestions?.("pane1")
    expect(questions?.length).toBe(1)
    expect(questions?.[0]?.questions[0]?.options.length).toBe(2)

    await bridge.replyQuestion?.("pane1", {
      requestID: questions![0]!.id,
      answers: [["修复登录态问题 — 已完成测试"]],
    })
    expect(sentDataPayloads(await readCalls())).toEqual(["\x1b[B", "\r"])

    const enScreen = [
      "┌ sessions ──────────────────────────────┐",
      "│   Old Session (pinned) — preview  /repo │",
      "│ ▸ Current Session — hello  /repo · ● running │",
      "│ enter open · 1-9 pinned · / search · r rename · esc close │",
      "└────────────────────────────────────────┘",
    ].join("\n")
    const enDetected = MttyBridge.detectTerminalScreenQuestion(enScreen, "pane5")
    expect(enDetected?.selectedIndex).toBe(1)
    expect(enDetected?.request.questions[0]?.options).toEqual([
      { label: "Old Session (pinned) — preview", description: "/repo" },
      { label: "Current Session — hello", description: "/repo · ● running" },
    ])
  })

  test("readTranscript returns undefined for bare shells and non-agy CLIs even when screen text matches an agy transcript", async () => {
    const dir = await mkdtemp(path.join(os.tmpdir(), "mtty-no-hijack-"))
    tempDirs.push(dir)
    const agyRoot = path.join(dir, "agy")
    const convID = "c8ce7a91-4edd-4c79-81eb-46e76c39f4f1"
    const logDir = path.join(agyRoot, "brain", convID, ".system_generated", "logs")
    await mkdir(logDir, { recursive: true })
    await writeFile(
      path.join(logDir, "transcript.jsonl"),
      [
        JSON.stringify({
          step_index: 1,
          source: "USER_EXPLICIT",
          type: "USER_INPUT",
          status: "DONE",
          content: "<USER_REQUEST>\nError: spawn EFTYPE\n</USER_REQUEST>",
        }),
        JSON.stringify({
          step_index: 2,
          type: "PLANNER_RESPONSE",
          status: "DONE",
          content: "重新安装即可：\nnpm install -g @openai/codex@latest\nchanged 2 packages in 22s",
        }),
      ].join("\n"),
    )

    const shellScreen = [
      "D:\\>codex",
      "Error: spawn EFTYPE",
      "PS D:\\> npm install -g @openai/codex@latest",
      "changed 2 packages in 22s",
      "D:\\>",
    ].join("\n")
    const { cliPath: shellCli } = await createFakeCli({ screenText: shellScreen })
    const shellBridge = MttyBridge.make({ cli: shellCli, agyRoot })
    expect(
      await shellBridge.readTranscript?.({
        sessionID: "mtty:pane6",
        paneID: "pane6",
        title: "[终端] cmd.exe",
        rawTitle: "C:\\Windows\\system32\\cmd.exe",
      }),
    ).toBeUndefined()

    const codexScreen = [
      "OpenAI Codex v0.180.0",
      "Error: spawn EFTYPE",
      "npm install -g @openai/codex@latest",
      "gpt-5.4-codex · medium · 90% context left",
    ].join("\n")
    const { cliPath: codexCli } = await createFakeCli({ screenText: codexScreen })
    const codexBridge = MttyBridge.make({ cli: codexCli, agyRoot })
    expect(
      await codexBridge.readTranscript?.({
        sessionID: "mtty:pane7",
        paneID: "pane7",
        title: "[终端] shell 7",
        rawTitle: "shell 7",
      }),
    ).toBeUndefined()
  })

  test("resolves miao TUI transcript for short CJK ❯ prompts and respects WAL mtime", async () => {
    const { Database } = await import("bun:sqlite")
    const dir = await mkdtemp(path.join(os.tmpdir(), "miao-wal-storage-"))
    const dbPath = path.join(dir, "active.db")
    const db = new Database(dbPath)
    db.exec(`
      CREATE TABLE engine_session (id TEXT PRIMARY KEY, title TEXT, updated_at_ms INTEGER);
      CREATE TABLE engine_event (session_id TEXT, seq INTEGER, kind TEXT, data TEXT, recorded_at_ms INTEGER);
    `)
    db.query("INSERT INTO engine_session VALUES (?, ?, ?)").run("ses_short_zh", "你好", 1000)
    db.query("INSERT INTO engine_event VALUES (?, ?, ?, ?, ?)").run(
      "ses_short_zh",
      1,
      "input.promoted",
      JSON.stringify({ prompt: "你好" }),
      1001,
    )
    db.query("INSERT INTO engine_event VALUES (?, ?, ?, ?, ?)").run(
      "ses_short_zh",
      2,
      "message.committed",
      JSON.stringify({ content: [{ type: "text", text: "好的。" }] }),
      1002,
    )
    db.close()

    const screen = ["miao v0.5.49", "❯ 你好", "● 好的。", "  ✓ assistant"].join("\n")
    const matched = await MttyBridge.resolveMiaoTranscriptFromStorage(dir, {
      plainScreen: screen,
      rawTitle: "miao",
    })
    expect(matched?.id).toBe("ses_short_zh")
    expect(matched?.source).toBe("miao")
    expect(matched?.turns.map((t) => `${t.role}:${t.text}`)).toEqual(["user:你好", "assistant:好的。"])
  })
})

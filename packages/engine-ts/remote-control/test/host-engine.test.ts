import { describe, expect, test } from "bun:test"
import { mkdtemp, readFile, rm, writeFile } from "node:fs/promises"
import os from "node:os"
import path from "node:path"
import { ControlAgent } from "../src/agent"
import { ControlHostEngine, selectLanUploadURLs } from "../src/host-engine"
import { SecureChannel } from "../src/secure-channel"
import { MttyBridge } from "../src/mtty-bridge"

const id = crypto.randomUUID()
const request = (payload: unknown, extra: Partial<ControlAgent.Request> = {}): ControlAgent.Request => ({
  version: 1,
  requestID: id,
  hostID: "host-000000000000",
  runtimeID: "runtime-00000000",
  grantID: "grant-0000000000",
  grantVersion: 1,
  method: "session.list",
  operationID: id,
  payload,
  ...extra,
})
const context = {} as ControlAgent.Context

function fixture(handlers: Record<string, (params: unknown) => unknown> = {}) {
  const calls: Array<{ method: string; params: unknown }> = []
  const engine: ControlHostEngine.Engine = {
    request: async (method, params) => {
      calls.push({ method, params })
      const handler = handlers[method]
      if (!handler) throw Object.assign(new Error("missing"), { code: "invalid_request" })
      return handler(params)
    },
    command: async (method) => {
      calls.push({ method, params: undefined })
      const handler = handlers[method]
      if (!handler) throw Object.assign(new Error("missing"), { code: "invalid_request" })
      return handler(undefined)
    },
    admit: async (input, resume, attachments) => {
      calls.push({ method: "admit", params: { input, resume, attachments } })
      return { input_id: input.input_id, admitted_seq: 4, duplicate: false, pending: true }
    },
  }
  return { engine, calls, methods: ControlHostEngine.methods(engine) }
}

const rows = [
  { session_id: "one", title: "First", location: "p1", updated_at_ms: 1000, pinned_at_ms: 500, preview: { text: "alpha" } },
  { session_id: "two", title: "Second", location: "p2", updated_at_ms: 2000, archived_at_ms: 1500 },
  { session_id: "three", title: "Third", location: "p1", parent_session_id: "one" },
]

describe("ControlHostEngine session reads", () => {
  test("lists catalog rows as Session.Info and scopes by project", async () => {
    const { methods } = fixture({ session_catalog: () => rows })
    const page = (await methods["session.list"]!(request({}, { projectID: "p1" }), context)) as {
      data: Array<Record<string, unknown>>
      cursor: { next?: string }
    }
    expect(page.data.map((row) => row.id)).toEqual(["one", "three"])
    expect(page.data[0]).toMatchObject({ title: "First", projectID: "p1", time: { updated: 1000, pinned: 500 } })
    expect(page.data[1]).toMatchObject({ parentID: "one" })
    expect(page.cursor.next).toBeUndefined()
  })

  test("searches titles and previews and pages with an opaque cursor", async () => {
    const { methods } = fixture({ session_catalog: () => rows })
    const first = (await methods["session.list"]!(request({ limit: 2 }), context)) as {
      data: Array<{ id: string }>
      cursor: { next?: string }
    }
    expect(first.data.map((row) => row.id)).toEqual(["one", "two"])
    expect(first.cursor.next).toBe("2")
    const second = (await methods["session.list"]!(request({ limit: 2, cursor: "2" }), context)) as {
      data: Array<{ id: string }>
    }
    expect(second.data.map((row) => row.id)).toEqual(["three"])
    const search = (await methods["session.list"]!(request({ search: "alpha" }), context)) as {
      data: Array<{ id: string }>
    }
    expect(search.data.map((row) => row.id)).toEqual(["one"])
  })

  test("session.get answers not_found for an unknown Session", async () => {
    const { methods } = fixture({ session_catalog: () => rows })
    await expect(methods["session.get"]!(request({}, { sessionID: "missing" }), context)).rejects.toBeInstanceOf(
      ControlAgent.RequestError,
    )
  })

  test("lists distinct visible projects from the session catalog", async () => {
    const { methods } = fixture({ session_catalog: () => rows })
    const listed = (await methods["project.list"]!(request({}, { method: "project.list" }), context)) as {
      data: Array<{ id: string; name: string; directories: Array<{ id: string; name: string }> }>
    }
    expect(listed.data.map((project) => project.id)).toEqual(["p1", "p2"])
    expect(listed.data[0]?.directories[0]?.id).toBe("p1")
    const pending = (await methods["pending.list"]!(request({}, { method: "pending.list" }), context)) as {
      data: unknown[]
    }
    expect(pending.data).toEqual([])
  })

  test("bridges live mtty terminal panes into session.list, session.events, session.prompt, and session.interrupt", async () => {
    const sent: string[] = []
    let interrupted = false
    const mtty: MttyBridge.Client = {
      listPanes: async () => [
        { sessionID: "mtty:pane50", paneID: "pane50", title: "[终端] agy --dangerously-skip-permissions" },
      ],
      readScreen: async () => ({ text: "Antigravity ready\n> hello", truncated: false }),
      sendPrompt: async (_pane, text) => {
        sent.push(text)
      },
      interrupt: async () => {
        interrupted = true
      },
    }
    const { engine } = fixture({ session_catalog: () => rows })
    const methods = ControlHostEngine.methods(engine, { mtty, runtimeID: "runtime-test-0001" })
    const listed = (await methods["session.list"]!(request({}), context)) as {
      data: Array<{ id: string; title: string; projectID: string }>
    }
    expect(listed.data[0]).toMatchObject({
      id: "mtty:pane50",
      title: "[终端] agy --dangerously-skip-permissions",
      projectID: "mtty",
      active: true,
    })
    const events = (await methods["session.events"]!(
      request({ after: 0, limit: 100 }, { method: "session.events", sessionID: "mtty:pane50" }),
      context,
    )) as {
      data: Array<{ type: string }>
      cursor: number
      live: { epoch: string; messageID: string; parts: Array<{ id: string; text: string }> }
    }
    expect(events.data.map((e) => e.type)).toEqual([
      "session.next.info.updated",
      "session.next.step.started",
      "session.next.text.started",
      "session.next.reasoning.started",
    ])
    expect(events.live.messageID).toBe("mtty_screen_pane50")
    expect(events.live.parts[0]).toMatchObject({ id: "screen", text: "Antigravity ready\n> hello" })
    await methods["session.prompt"]!(
      request({ text: "continue please" }, { method: "session.prompt", sessionID: "mtty:pane50" }),
      context,
    )
    expect(sent).toEqual(["continue please"])
    await methods["session.interrupt"]!(
      request({}, { method: "session.interrupt", sessionID: "mtty:pane50" }),
      context,
    )
    expect(interrupted).toBe(true)
  })

  test("strips TUI sidebars, horizontal rules, and tool noise while preserving live terminal activity", () => {
    const raw = [
      "────────────────────────────",
      "● 找到两个叠加原因：1. 僵尸进程 2. 重连校验        │  24H · 工作区",
      "| 待办 3/5",
      '{"mergeCommit":{"state":"MERGED"}}',
      "○ Thought for 2m 42s (checking AppModel.swift)",
      "● Ran 5 commands (ctrl+o to expand)",
      "Running command... 5s",
      "────────────────────────────",
      "? for shortcuts          accept-edits · Gemini 4 Neon · high",
    ].join("\n")
    const cleaned = MttyBridge.cleanTerminalScreen(raw)
    expect(cleaned.text).toBe("找到两个叠加原因：1. 僵尸进程 2. 重连校验")
    expect(cleaned.activity).toBe("正在执行命令…")
  })

  test("projects structured agy transcripts with ephemeral live activity that clears on completion", async () => {
    const jsonl = [
      JSON.stringify({
        step_index: 10,
        source: "USER_EXPLICIT",
        type: "USER_INPUT",
        created_at: "2026-12-05T12:00:00Z",
        content: "<USER_REQUEST>\n检查为什么断连\n</USER_REQUEST>\n<ADDITIONAL_METADATA>ignored</ADDITIONAL_METADATA>",
      }),
      JSON.stringify({
        step_index: 11,
        source: "MODEL",
        type: "PLANNER_RESPONSE",
        created_at: "2026-12-05T12:00:01Z",
        tool_calls: [{ name: "read_file", args: { Path: '"C:\\\\repo\\\\AppModel.swift"' } }],
      }),
      JSON.stringify({
        step_index: 12,
        source: "MODEL",
        type: "PLANNER_RESPONSE",
        created_at: "2026-12-05T12:00:05Z",
        content: "已找到原因并修复。",
      }),
      JSON.stringify({
        step_index: 13,
        source: "USER_EXPLICIT",
        type: "USER_INPUT",
        created_at: "2026-12-05T12:01:00Z",
        content: "<USER_REQUEST>\n继续优化连接速度\n</USER_REQUEST>",
      }),
      JSON.stringify({
        step_index: 14,
        source: "MODEL",
        type: "PLANNER_RESPONSE",
        created_at: "2026-12-05T12:01:02Z",
        tool_calls: [{ name: "read_file", args: { Path: '"C:\\\\repo\\\\HubAccount.swift"' } }],
      }),
    ].join("\n")
    const parsed = MttyBridge.parseAgyTranscript(jsonl)
    expect(parsed.turns.map((turn) => ({ role: turn.role, text: turn.text }))).toEqual([
      { role: "user", text: "检查为什么断连" },
      { role: "assistant", text: "已找到原因并修复。" },
      { role: "user", text: "继续优化连接速度" },
    ])
    expect(parsed.activity).toBe("正在查看 HubAccount.swift…")
    expect(parsed.activityStep).toBe(13)

    const mtty: MttyBridge.Client = {
      listPanes: async () => [{ sessionID: "mtty:pane50", paneID: "pane50", title: "[终端] agy" }],
      readScreen: async () => ({ text: "", truncated: false }),
      readTranscript: async () => ({
        id: "conv-1",
        title: "Remote Control Debug",
        turns: parsed.turns,
        activity: parsed.activity,
        activityStep: parsed.activityStep,
      }),
      sendPrompt: async () => {},
      interrupt: async () => {},
    }
    const { engine } = fixture({ session_catalog: () => rows })
    const methods = ControlHostEngine.methods(engine, { mtty, runtimeID: "runtime-test-0001" })
    const page = (await methods["session.events"]!(
      request({ after: 0, limit: 100 }, { method: "session.events", sessionID: "mtty:pane50" }),
      context,
    )) as {
      data: Array<{ type: string }>
      live: { messageID: string; parts: Array<{ id: string; kind: string; text: string }> }
    }
    expect(page.data.map((event) => event.type)).toContain("session.next.prompted")
    expect(page.data.map((event) => event.type)).toContain("session.next.text.ended")
    expect(page.live.messageID).toBe("agy_live_13")
    expect(page.live.parts[0]).toMatchObject({ id: "activity", kind: "reasoning", text: "正在查看 HubAccount.swift…" })
    const pending = (await methods["session.pending"]!(
      request({}, { method: "session.pending", sessionID: "mtty:pane50" }),
      context,
    )) as { execution: { type: string } }
    expect(pending.execution.type).toBe("running")
  })

  test("detects idle/interrupted/exited terminal screens and clears canceled agy transcript activity", () => {
    expect(
      MttyBridge.isTerminalIdle("⡿ Running command...\n>\n────────────\nesc to cancel"),
    ).toBe(false)
    expect(
      MttyBridge.isTerminalIdle(
        "> 你改改 我自己上传\n⎿  Interrupted · What should Antigravity CLI do instead?\n────────────\n? for shortcuts",
      ),
    ).toBe(true)
    expect(MttyBridge.isTerminalIdle("C:\\workspace\\github\\miao>")).toBe(true)
    expect(MttyBridge.isTerminalIdle("")).toBe(false)

    const canceled = MttyBridge.parseAgyTranscript(
      [
        JSON.stringify({
          step_index: 20,
          source: "USER_EXPLICIT",
          type: "USER_INPUT",
          created_at: "2026-12-06T12:00:00Z",
          content: "<USER_REQUEST>\n停一下\n</USER_REQUEST>",
        }),
        JSON.stringify({
          step_index: 21,
          source: "MODEL",
          type: "PLANNER_RESPONSE",
          status: "CANCELED",
          created_at: "2026-12-06T12:00:01Z",
        }),
      ].join("\n"),
    )
    expect(canceled.turns).toHaveLength(1)
    expect(canceled.activity).toBeUndefined()
  })

  test("interrupting a mtty transcript pane immediately clears running state, closes live activity, and ignores duplicate taps", async () => {
    let interruptCalls = 0
    let transcript: MttyBridge.TranscriptSnapshot = {
      id: "conv-stop",
      title: "Anvil",
      turns: [{ step: 1678, role: "user", text: "你改改 我自己上传", timestamp: 1_700_000_000_000 }],
      activity: "正在思考分析…",
      activityStep: 1678,
    }
    const mtty: MttyBridge.Client = {
      listPanes: async () => [{ sessionID: "mtty:pane61", paneID: "pane61", title: "[终端] Anvil" }],
      readScreen: async () => ({ text: "", truncated: false }),
      readTranscript: async () => transcript,
      sendPrompt: async () => {
        transcript = {
          ...transcript,
          turns: [
            ...transcript.turns,
            { step: 1679, role: "user", text: "继续", timestamp: 1_700_000_005_000 },
          ],
          activity: "正在思考分析…",
          activityStep: 1679,
        }
      },
      interrupt: async () => {
        interruptCalls += 1
      },
    }
    const { engine } = fixture({ session_catalog: () => rows })
    const methods = ControlHostEngine.methods(engine, { mtty, runtimeID: "runtime-test-0001" })

    const first = (await methods["session.events"]!(
      request({ after: 0, limit: 100 }, { method: "session.events", sessionID: "mtty:pane61" }),
      context,
    )) as { cursor: number; live?: { messageID: string } }
    expect(first.live?.messageID).toBe("agy_live_1678")

    const beforePending = (await methods["session.pending"]!(
      request({}, { method: "session.pending", sessionID: "mtty:pane61" }),
      context,
    )) as { execution: { type: string } }
    expect(beforePending.execution.type).toBe("running")

    // First interrupt sends once and clears execution state immediately.
    await methods["session.interrupt"]!(
      request({ executionID: "mtty:pane61" }, { method: "session.interrupt", sessionID: "mtty:pane61" }),
      context,
    )
    expect(interruptCalls).toBe(1)

    // Rapid second interrupt is ignored so it cannot double-signal and exit the CLI session.
    await methods["session.interrupt"]!(
      request({ executionID: "mtty:pane61" }, { method: "session.interrupt", sessionID: "mtty:pane61" }),
      context,
    )
    expect(interruptCalls).toBe(1)

    const afterPending = (await methods["session.pending"]!(
      request({}, { method: "session.pending", sessionID: "mtty:pane61" }),
      context,
    )) as { execution: { type: string } }
    expect(afterPending.execution.type).toBe("idle")

    // Follow-up events close the in-progress live assistant step even if the transcript file did not change.
    const closed = (await methods["session.events"]!(
      request({ after: first.cursor, limit: 100, waitMs: 50 }, { method: "session.events", sessionID: "mtty:pane61" }),
      context,
    )) as { data: Array<{ type: string; data: Record<string, unknown> }>; live?: unknown }
    expect(closed.live).toBeUndefined()
    expect(closed.data.map((event) => event.type)).toEqual([
      "session.next.reasoning.ended",
      "session.next.step.ended",
    ])
    expect(closed.data[1]?.data).toMatchObject({ assistantMessageID: "agy_live_1678", finish: "cancelled" })

    // A new prompt clears the interrupt guard so the new turn can run and be interrupted normally.
    await methods["session.prompt"]!(
      request({ text: "继续" }, { method: "session.prompt", sessionID: "mtty:pane61" }),
      context,
    )
    const resumed = (await methods["session.events"]!(
      request({ after: 0, limit: 100 }, { method: "session.events", sessionID: "mtty:pane61" }),
      context,
    )) as { live?: { messageID: string } }
    expect(resumed.live?.messageID).toBe("agy_live_1679")
    await methods["session.interrupt"]!(
      request({ executionID: "mtty:pane61" }, { method: "session.interrupt", sessionID: "mtty:pane61" }),
      context,
    )
    expect(interruptCalls).toBe(2)
  })

  test("promotes a miao session hosted inside a mtty tab to active and omits the duplicate terminal pane", async () => {
    const mtty: MttyBridge.Client = {
      listPanes: async () => [
        { sessionID: "mtty:pane58", paneID: "pane58", title: "[终端] Alpha build…", rawTitle: "Alpha build…" },
        { sessionID: "mtty:pane50", paneID: "pane50", title: "[终端] agy", rawTitle: "cmd.exe - agy" },
      ],
      readScreen: async () => ({ text: "", truncated: false }),
      sendPrompt: async () => {},
      interrupt: async () => {},
    }
    const { engine } = fixture({
      session_catalog: () => [
        { session_id: "ses_alpha", location: "D:\\", title: "Alpha build investigation", updated_at_ms: 200 },
        { session_id: "ses_old", location: "D:\\", title: "Older closed task", updated_at_ms: 100 },
      ],
    })
    const methods = ControlHostEngine.methods(engine, { mtty, runtimeID: "runtime-test-0001" })
    const listed = (await methods["session.list"]!(request({}), context)) as {
      data: Array<{ id: string; active?: boolean }>
    }
    expect(listed.data.map((item) => ({ id: item.id, active: item.active }))).toEqual([
      { id: "ses_alpha", active: true },
      { id: "mtty:pane50", active: true },
      { id: "ses_old", active: false },
    ])
  })

  test("projects ask_question prompts and user answers in agy transcripts", () => {
    const jsonl = [
      JSON.stringify({
        step_index: 20,
        source: "MODEL",
        type: "PLANNER_RESPONSE",
        created_at: "2026-12-06T01:42:33Z",
        tool_calls: [
          {
            name: "ask_question",
            args: {
              questions: JSON.stringify([
                { question: "生效范围选哪个？", options: ["本机 + 远程", "仅远程"] },
              ]),
            },
          },
        ],
      }),
      JSON.stringify({
        step_index: 21,
        source: "MODEL",
        type: "GENERIC",
        status: "DONE",
        created_at: "2026-12-06T01:43:00Z",
        content: "Duration: 10s\nA1: 本机 + 远程",
      }),
    ].join("\n")
    const parsed = MttyBridge.parseAgyTranscript(jsonl)
    expect(parsed.turns.map((turn) => ({ role: turn.role, text: turn.text }))).toEqual([
      { role: "assistant", text: "**提问**：生效范围选哪个？\n- 本机 + 远程\n- 仅远程" },
      { role: "user", text: "A1: 本机 + 远程" },
    ])
  })

  test("streams chunked file uploads up to 2 GB via session.upload and advertises maxUploadBytes", async () => {
    const dir = await mkdtemp(path.join(os.tmpdir(), "miao-upload-test-"))
    try {
      const { engine } = fixture({ session_catalog: () => rows })
      const methods = ControlHostEngine.methods(engine, { uploadDir: dir })
      const caps = (await methods.capabilities!(request({}, { method: "capabilities" }), context)) as {
        maxUploadBytes: number
      }
      expect(caps.maxUploadBytes).toBe(2 * 1024 * 1024 * 1024)

      const full = Buffer.from("hello-chunked-upload-payload")
      const part1 = full.subarray(0, 10)
      const part2 = full.subarray(10)
      const r1 = (await methods["session.upload"]!(
        request(
          {
            uploadID: "upload_test_0001",
            name: "demo.txt",
            offset: 0,
            totalBytes: full.byteLength,
            data: part1.toString("base64"),
            done: false,
          },
          { method: "session.upload" },
        ),
        context,
      )) as { received: number; done: boolean }
      expect(r1.received).toBe(10)
      expect(r1.done).toBe(false)

      const r2 = (await methods["session.upload"]!(
        request(
          {
            uploadID: "upload_test_0001",
            name: "demo.txt",
            offset: 10,
            totalBytes: full.byteLength,
            data: part2.toString("base64"),
            done: true,
          },
          { method: "session.upload" },
        ),
        context,
      )) as { received: number; done: boolean; path: string }
      expect(r2.received).toBe(full.byteLength)
      expect(r2.done).toBe(true)
      expect(await readFile(r2.path, "utf8")).toBe("hello-chunked-upload-payload")
    } finally {
      await rm(dir, { recursive: true, force: true })
    }
  })

  test("creates a new miao session via session.create and omits creatable directories for virtual mtty project", async () => {
    const created: Array<{ id: string; projectID: string }> = []
    const renamed: Array<{ session_id: string; title: string }> = []
    const opened: Array<{ id: string; cwd: string }> = []
    const mtty: MttyBridge.Client = {
      listPanes: async () => [{ sessionID: "mtty:pane50", paneID: "pane50", title: "[终端] agy" }],
      readScreen: async () => ({ text: "", truncated: false }),
      sendPrompt: async () => {},
      interrupt: async () => {},
      openSession: async (id, cwd) => {
        opened.push({ id, cwd })
      },
    }
    const { engine } = fixture({
      session_catalog: () => rows,
      rename: (params) => {
        renamed.push(params as { session_id: string; title: string })
        return { accepted: true }
      },
    })
    const methods = ControlHostEngine.methods(engine, {
      mtty,
      onSessionCreated: (id, projectID) => created.push({ id, projectID }),
    })
    const projects = (await methods["project.list"]!(request({}), context)) as {
      data: Array<{ id: string; directories: unknown[] }>
    }
    expect(projects.data.find((p) => p.id === "mtty")?.directories).toEqual([])
    const res = (await methods["session.create"]!(
      request({ directoryID: "/repo/alpha" }, { method: "session.create", projectID: "/repo/alpha" }),
      context,
    )) as { status: string; data: { id: string; projectID: string; active: boolean } }
    expect(res.status).toBe("completed")
    expect(res.data.id.startsWith("ses_")).toBe(true)
    expect(res.data.projectID).toBe("/repo/alpha")
    expect(res.data.active).toBe(true)
    expect(renamed).toHaveLength(1)
    expect(created).toEqual([{ id: res.data.id, projectID: "/repo/alpha" }])
    expect(opened).toEqual([{ id: res.data.id, cwd: "/repo/alpha" }])

    // Exact retry must not spawn a duplicate terminal tab.
    await methods["session.create"]!(
      request({ directoryID: "/repo/alpha" }, { method: "session.create", projectID: "/repo/alpha" }),
      context,
    )
    expect(opened).toHaveLength(1)
  })

  test("initializes a one-time direct LAN HTTP upload ticket and streams binary bytes to disk", async () => {
    const tmpDir = await mkdtemp(path.join(os.tmpdir(), "miao-direct-upload-"))
    try {
      const { engine } = fixture({})
      const methods = ControlHostEngine.methods(engine, { uploadDir: tmpDir, directUploadHost: "127.0.0.1" })
      const payload = Buffer.alloc(200_000, 0x5a)
      const init = (await methods["session.upload"]!(
        request({ mode: "init", uploadID: "up_direct_test01", name: "clip.mp4", totalBytes: payload.byteLength }, { sessionID: "one" }),
        context,
      )) as { status: string; directURLs?: string[]; token?: string; maxChunkBytes?: number }
      expect(init.status).toBe("completed")
      expect(init.directURLs?.length).toBe(1)
      expect(init.token?.length).toBe(64)
      expect(init.maxChunkBytes).toBe(92 * 1024)

      const uploadURL = init.directURLs![0]!
      const health = await fetch(new URL("/health", uploadURL))
      expect(health.status).toBe(200)

      const rejected = await fetch(uploadURL, {
        method: "PUT",
        headers: { authorization: "Bearer wrong" },
        body: payload,
      })
      expect(rejected.status).toBe(401)

      const ok = await fetch(uploadURL, {
        method: "PUT",
        headers: { authorization: `Bearer ${init.token!}`, "content-type": "application/octet-stream" },
        body: payload,
      })
      expect(ok.status).toBe(200)
      const body = (await ok.json()) as { ok: boolean; path: string; bytes: number }
      expect(body.ok).toBe(true)
      expect(body.bytes).toBe(payload.byteLength)
      expect(await Bun.file(body.path).bytes()).toEqual(new Uint8Array(payload))

      // Single-use ticket cannot be replayed.
      const replay = await fetch(uploadURL, {
        method: "PUT",
        headers: { authorization: `Bearer ${init.token!}` },
        body: payload,
      })
      expect(replay.status).toBe(404)
    } finally {
      await rm(tmpDir, { recursive: true, force: true })
    }
  })
})

describe("ControlHostEngine events and pending", () => {
  test("projects the snapshot into a page and respects after", async () => {
    const snapshot = { title: "One", messages: [{ seq: 1, role: "user", content: [{ type: "text", text: "hi" }] }] }
    const { methods } = fixture({ snapshot: () => snapshot })
    const page = (await methods["session.events"]!(request({ after: 0, limit: 100 }), context)) as {
      data: Array<{ type: string }>
      cursor: number
      hasMore: boolean
    }
    expect(page.data.map((event) => event.type)).toEqual(["session.next.info.updated", "session.next.prompted"])
    expect(page.cursor).toBe(2)
    expect(page.hasMore).toBe(false)
    const after = (await methods["session.events"]!(request({ after: 2 }), context)) as { data: unknown[] }
    expect(after.data).toEqual([])
  })

  test("maps the snapshot's waiting work onto the pending shape", async () => {
    const { methods } = fixture({
      snapshot: () => ({
        active_run: "run-1",
        approvals: [{ id: "approval-1", action: "bash", resources: ["ls"] }],
        questions: [{ id: "question-1" }],
        pending: [{ input_id: "input-1", delivery: "steer" }],
      }),
    })
    const pending = (await methods["session.pending"]!(request({}, { sessionID: "one" }), context)) as Record<string, unknown>
    expect(pending).toEqual({
      execution: { type: "running", executionID: "run-1" },
      permissions: [{ id: "approval-1", action: "bash", resources: ["ls"] }],
      questions: [{ id: "question-1" }],
      inputs: { data: [{ input_id: "input-1", delivery: "steer", id: "input-1" }] },
    })
  })
})

describe("ControlHostEngine writes", () => {
  test("prompt admits under a stable input id and keeps attachments", async () => {
    const { calls, methods } = fixture({})
    const data = Buffer.from("hello").toString("base64")
    const result = await methods["session.prompt"]!(
      request({ text: "hi", attachments: [{ mimeType: "text/plain", name: "a.txt", data }] }, { sessionID: "one" }),
      context,
    )
    expect(result).toMatchObject({ status: "accepted", sessionID: "one", admittedSeq: 4 })
    const admission = calls.find((call) => call.method === "admit")?.params as {
      input: { session_id: string; input_id: string; prompt: string; delivery: string }
      attachments: Array<{ mime: string; data: string; metadata?: Record<string, string> }>
    }
    expect(admission.input).toMatchObject({ session_id: "one", prompt: "hi", delivery: "steer" })
    expect(admission.input.input_id).toBe(admission.input.input_id.toLowerCase())
    expect(admission.attachments).toEqual([{ mime: "text/plain", data, metadata: { name: "a.txt" } }])
  })

  test("rename, pin, archive and remove reach their engine commands", async () => {
    const { calls, methods } = fixture({
      rename: () => ({ accepted: true }),
      pin: () => ({ accepted: true }),
      archive: () => ({ accepted: true }),
      remove: () => ({ accepted: true }),
    })
    await methods["session.rename"]!(request({ title: "New" }, { sessionID: "one" }), context)
    await methods["session.pin"]!(request({ pinned: true }, { sessionID: "one" }), context)
    await methods["session.archive"]!(request({ archived: true }, { sessionID: "one" }), context)
    await methods["session.remove"]!(request({}, { sessionID: "one" }), context)
    expect(calls.map((call) => call.method)).toEqual(["rename", "pin", "archive", "remove"])
    expect(calls[0]?.params).toEqual({ session_id: "one", title: "New" })
  })

  test("interrupt pins the observed run so a new run cannot be cancelled", async () => {
    const { calls, methods } = fixture({ cancel_if: () => ({ accepted: true }) })
    expect(await methods["session.interrupt"]!(request({ executionID: "run-1" }, { sessionID: "one" }), context)).toEqual({
      status: "completed",
    })
    expect(calls[0]).toEqual({ method: "cancel_if", params: { session_id: "one", run_id: "run-1" } })
  })

  test("a rejected interrupt answers rejected instead of claiming success", async () => {
    const { methods } = fixture({ cancel_if: () => ({ accepted: false }) })
    expect(await methods["session.interrupt"]!(request({ executionID: "old" }, { sessionID: "one" }), context)).toEqual({
      status: "rejected",
      code: "conflict",
    })
  })

  test("lists computer model catalog via selection.list and switches model and agent", async () => {
    const modelCatalog = [
      {
        route_id: "volcengine/deepseek-v4-1-flash-261017",
        protocol: "openai-chat",
        model: "deepseek-v4-1-flash-261017",
        model_key: "volcengine/deepseek-v4-1-flash-261017",
        variants: ["low", "high"],
        account: "default",
      },
      {
        route_id: "openai/gpt-5.4@work",
        protocol: "openai-responses",
        model: "gpt-5.4",
        model_key: "openai/gpt-5.4",
        variants: ["medium"],
        account: "work",
      },
    ]
    const { calls, methods } = fixture({
      model_catalog: () => modelCatalog,
      select_model: () => ({ changed: true }),
      mode: () => ({ accepted: true }),
    })
    const listed = (await methods["selection.list"]!(request({}, { sessionID: "one" }), context)) as {
      agents: Array<{ id: string }>
      models: Array<{ id: string; providerID: string; name: string; variants: Array<{ id: string }> }>
    }
    expect(listed.agents).toEqual([{ id: "build" }, { id: "plan" }])
    expect(listed.models).toEqual([
      {
        id: "volcengine/deepseek-v4-1-flash-261017",
        providerID: "volcengine",
        name: "deepseek-v4-1-flash-261017",
        variants: [{ id: "low" }, { id: "high" }],
      },
      {
        id: "openai/gpt-5.4@work",
        providerID: "openai",
        name: "gpt-5.4 (work)",
        variants: [{ id: "medium" }],
      },
    ])

    const switchedModel = await methods["session.switchModel"]!(
      request(
        { model: { id: "volcengine/deepseek-v4-1-flash-261017", providerID: "volcengine", variant: "high" } },
        { sessionID: "one" },
      ),
      context,
    )
    expect(switchedModel).toEqual({ status: "completed" })
    expect(calls.find((call) => call.method === "select_model")?.params).toEqual({
      session_id: "one",
      binding: {
        protocol: "openai-chat",
        model: "deepseek-v4-1-flash-261017",
        route_id: "volcengine/deepseek-v4-1-flash-261017",
        variant: "high",
      },
    })

    const switchedAgent = await methods["session.switchAgent"]!(
      request({ agent: "plan" }, { sessionID: "one" }),
      context,
    )
    expect(switchedAgent).toEqual({ status: "completed" })
    expect(calls.find((call) => call.method === "mode")?.params).toEqual({
      session_id: "one",
      mode: "plan",
    })
  })

  test("assigns strictly increasing durable seq for 0-indexed transcript steps", async () => {
    const bridge: MttyBridge.Client = {
      listPanes: async () => [
        { sessionID: "mtty:pane1", paneID: "pane1", title: "[终端] shell 1", rawTitle: "shell 1" },
      ],
      readScreen: async () => ({ text: "", truncated: false }),
      readTranscript: async () => ({
        id: "conv-step-zero",
        turns: [
          { step: 0, role: "user", text: "你好", timestamp: 1000 },
          { step: 1, role: "assistant", text: "你好！有什么我可以帮你的吗？", timestamp: 1001 },
        ],
      }),
      sendPrompt: async () => {},
      interrupt: async () => {},
    }
    const methods = ControlHostEngine.methods(
      {
        request: async () => ({}),
        command: async () => [],
        admit: async () => ({}),
      },
      { visible: () => true, mtty: bridge, runtimeID: "rt-step-zero" },
    )
    const page = (await methods["session.events"](
      request({ after: 0, limit: 100, waitMs: 0 }, { sessionID: "mtty:pane1", method: "session.events" }),
      context,
    )) as { data: Array<{ durable: { seq: number }; type: string }> }
    const seqs = page.data.map((event) => event.durable.seq)
    expect(seqs).toEqual([1, 11, 21, 22, 23, 24])
    for (let i = 1; i < seqs.length; i += 1) {
      expect(seqs[i]!).toBeGreaterThan(seqs[i - 1]!)
    }
  })

  test("advertised upload chunk fits inside SecureChannel 128 KiB plaintext frame", async () => {
    const uploadDir = await mkdtemp(path.join(os.tmpdir(), "miao-upload-frame-"))
    try {
      const methods = ControlHostEngine.methods(
        { request: async () => ({}), command: async () => [], admit: async () => ({}) },
        { visible: () => true, uploadDir, disableDirectUpload: true },
      )
      const init = (await methods["session.upload"]!(
        request(
          { mode: "init", uploadID: "up_framecheck01", name: "photo.png", mimeType: "image/png", totalBytes: 200_000 },
          { sessionID: "one", method: "session.upload", operationID: "11111111-1111-4111-8111-111111111111" },
        ),
        context,
      )) as { maxChunkBytes: number }
      expect(init.maxChunkBytes).toBe(92 * 1024)
      const raw = new Uint8Array(init.maxChunkBytes)
      const wire = new TextEncoder().encode(
        JSON.stringify({
          version: 1,
          requestID: "11111111-1111-4111-8111-111111111112",
          hostID: "edd24bfd-3ad3-43b8-9f74-ad02cd7da34b",
          runtimeID: "ec8e1954-327a-4aa7-a5e7-040f884b8cfa",
          grantID: "grant-00000000000000000000000000000000000000",
          grantVersion: 1,
          method: "session.upload",
          sessionID: "mtty:pane1",
          operationID: "11111111-1111-4111-8111-111111111113",
          payload: {
            uploadID: "up_framecheck01",
            name: "a-very-long-screenshot-filename-from-ios-photos-library.png",
            mimeType: "image/png",
            offset: 0,
            totalBytes: 200_000,
            data: Buffer.from(raw).toString("base64"),
            done: false,
          },
        }),
      )
      expect(wire.byteLength).toBeLessThanOrEqual(128 * 1024)
      const host = await SecureChannel.createIdentity()
      const client = await SecureChannel.createIdentity()
      const target = { hostID: "host-frame-000001", runtimeID: "runtime-frame-0001" }
      const started = await SecureChannel.startClient(client, target)
      const accepted = await SecureChannel.acceptClient(host, target, "conn-frame-00001", started.hello, client.publicKey)
      const connected = await started.finish(accepted.hello, host.publicKey)
      const sealed = await connected.channel.seal(wire)
      expect(sealed.length).toBeLessThanOrEqual(180 * 1024)
      const opened = await accepted.channel.open(sealed)
      expect(opened.byteLength).toBe(wire.byteLength)
    } finally {
      await rm(uploadDir, { recursive: true, force: true })
    }
  })

  test("persists inline attachments to disk when forwarding prompt to mtty pane", async () => {
    const uploadDir = await mkdtemp(path.join(os.tmpdir(), "miao-mtty-inline-"))
    const sent: Array<{ paneID: string; text: string }> = []
    try {
      const bridge: MttyBridge.Client = {
        listPanes: async () => [{ sessionID: "mtty:pane1", paneID: "pane1", title: "[终端] shell 1", rawTitle: "shell 1" }],
        readScreen: async () => ({ text: "", truncated: false }),
        sendPrompt: async (paneID, text) => {
          sent.push({ paneID, text })
        },
        interrupt: async () => {},
      }
      const methods = ControlHostEngine.methods(
        { request: async () => ({}), command: async () => [], admit: async () => ({}) },
        { visible: () => true, mtty: bridge, uploadDir },
      )
      await methods["session.prompt"]!(
        request(
          {
            text: "看看这张图",
            attachments: [
              { type: "image", name: "shot.png", mimeType: "image/png", data: Buffer.from("hello-img").toString("base64") },
            ],
          },
          { sessionID: "mtty:pane1", method: "session.prompt", operationID: "22222222-2222-4222-8222-222222222222" },
        ),
        context,
      )
      expect(sent.length).toBe(1)
      expect(sent[0]!.paneID).toBe("pane1")
      expect(sent[0]!.text).toContain("看看这张图")
      expect(sent[0]!.text).toContain("[附件已保存到电脑: ")
      expect(sent[0]!.text).toContain("shot.png]")
    } finally {
      await rm(uploadDir, { recursive: true, force: true })
    }
  })

  test("executes session.command for both miao engine sessions and mtty terminal panes", async () => {
    const bridge: MttyBridge.Client = {
      listPanes: async () => [{ sessionID: "mtty:pane1", paneID: "pane1", title: "[终端] codex", rawTitle: "codex" }],
      readScreen: async () => ({ text: "", truncated: false }),
      sendPrompt: async () => {},
      runCommand: async (_paneID, cmd) => ({
        rawText:
          cmd === "/usage"
            ? "5h limit: [██████████] 97% left (resets in 39m)\nWeekly limit: [███████░░░] 74% left (resets Thu 15:38)"
            : "ok",
        agent: { id: "codex", label: "Codex" },
      }),
      interrupt: async () => {},
    }
    const methods = ControlHostEngine.methods(
      {
        request: async (method) => {
          if (method === "usage") {
            return {
              turns: 3,
              context: { tokens: 10000, window: 100000 },
              tokens: { input: 5000, output: 1200, cacheRead: 2000 },
              cost: { spend: [{ currency: "USD", amount: 0.05 }] },
            }
          }
          if (method === "snapshot") return { model: "claude-sonnet" }
          return {}
        },
        command: async (method) => {
          if (method === "quota") {
            return {
              providers: [
                {
                  provider: "zhipuai-coding-plan",
                  plan: "pro",
                  windows: [{ id: "5h", label: "5 Hours", percent: 12, resets_at_ms: Date.now() + 30 * 60_000 }],
                },
              ],
            }
          }
          return []
        },
        admit: async () => ({}),
      },
      { visible: () => true, mtty: bridge, sleep: async () => {} },
    )

    const termRes = await methods["session.command"]!(
      request({ command: "/usage" }, { sessionID: "mtty:pane1", method: "session.command" }),
      context,
    )
    expect(termRes.status).toBe("completed")
    expect(termRes.title).toBe("智能体使用限额")
    expect(termRes.subtitle).toBe("Codex")
    expect(termRes.windows[0]?.label).toBe("5 小时使用限额")
    expect(termRes.windows[0]?.remainingPercent).toBe(97)
    expect(termRes.windows[1]?.label).toBe("每周使用限额")
    expect(termRes.windows[1]?.remainingPercent).toBe(74)

    const miaoRes = await methods["session.command"]!(
      request({ command: "/usage" }, { sessionID: "one", method: "session.command" }),
      context,
    )
    expect(miaoRes.status).toBe("completed")
    expect(miaoRes.subtitle).toBe("miao · zhipuai-coding-plan (pro)")
    expect(miaoRes.windows[0]?.remainingPercent).toBe(88)
    expect(miaoRes.metrics.some((m) => m.label === "当前模型" && m.value === "claude-sonnet")).toBe(true)
  })

  test("creates a new mtty terminal pane and routes immediate delivery to sendImmediate", async () => {
    const createdDirs: Array<string | undefined> = []
    const immediateCalls: Array<{ paneID: string; text: string }> = []
    const bridge: MttyBridge.Client = {
      listPanes: async () => [{ sessionID: "mtty:pane1", paneID: "pane1", title: "[终端] agy", rawTitle: "agy" }],
      readScreen: async () => ({ text: "", truncated: false }),
      sendPrompt: async () => {},
      sendImmediate: async (paneID, text) => {
        immediateCalls.push({ paneID, text })
      },
      createPane: async (cwd) => {
        createdDirs.push(cwd)
        return { sessionID: "mtty:pane99", paneID: "pane99", title: "[终端] shell 2", rawTitle: "shell 2" }
      },
      listDirectories: async () => [{ id: "D:\\workspace", name: "workspace", path: "D:\\workspace" }],
      interrupt: async () => {},
    }
    const methods = ControlHostEngine.methods(
      { request: async () => ({}), command: async () => [], admit: async () => ({}) },
      { visible: () => true, mtty: bridge },
    )

    const projects = (await methods["project.list"]!(request({}, { method: "project.list" }), context)) as {
      data: Array<{ id: string; directories: Array<{ id: string; name: string; path?: string }> }>
    }
    expect(projects.data[0]?.id).toBe(MttyBridge.PROJECT_ID)
    expect(projects.data[0]?.directories).toEqual([{ id: "D:\\workspace", name: "workspace", path: "D:\\workspace" }])

    const created = (await methods["session.create"]!(
      request({ kind: "terminal", directoryID: "D:" }, { projectID: MttyBridge.PROJECT_ID, method: "session.create" }),
      context,
    )) as { status: string; data: { id: string; projectID: string } }
    expect(created.status).toBe("completed")
    expect(created.data.id).toBe("mtty:pane99")
    expect(created.data.projectID).toBe(MttyBridge.PROJECT_ID)
    expect(createdDirs).toEqual(["D:\\"])

    await methods["session.prompt"]!(
      request(
        { text: "立刻处理这个", delivery: "immediate" },
        { sessionID: "mtty:pane1", method: "session.prompt", operationID: "33333333-3333-4333-8333-333333333331" },
      ),
      context,
    )
    await methods["session.prompt"]!(
      request(
        { text: "", delivery: "immediate" },
        { sessionID: "mtty:pane1", method: "session.prompt", operationID: "33333333-3333-4333-8333-333333333332" },
      ),
      context,
    )
    expect(immediateCalls).toEqual([
      { paneID: "pane1", text: "立刻处理这个" },
      { paneID: "pane1", text: "" },
    ])

    const snippets = MttyBridge.parseMttySnippetsToml(
      '[[snippet]]\nname = "miao"\ncommand = "miao --auto"\n\n[[snippet]]\nname = "disk"\ncommand = "df -h"\n',
    )
    expect(snippets).toEqual([
      { name: "miao", command: "miao --auto" },
      { name: "disk", command: "df -h" },
    ])
  })

  test("lists host root drives and nested subdirectories via fs.list", async () => {
    const tmpRoot = await mkdtemp(path.join(os.tmpdir(), "miao-fs-browse-"))
    try {
      const { mkdir, writeFile } = await import("node:fs/promises")
      await mkdir(path.join(tmpRoot, "alpha", "child1"), { recursive: true })
      await writeFile(path.join(tmpRoot, "alpha", "plain-file.txt"), "hello")
      await mkdir(path.join(tmpRoot, "beta"), { recursive: true })
      await mkdir(path.join(tmpRoot, ".local"), { recursive: true })

      const { methods } = fixture()
      const rootRes = (await methods["fs.list"]!(request({}, { method: "fs.list" }), context)) as {
        status: string
        isRoot: boolean
        entries: Array<{ name: string; path: string; kind: string }>
      }
      expect(rootRes.status).toBe("completed")
      expect(rootRes.isRoot).toBe(true)
      expect(rootRes.entries.length).toBeGreaterThan(0)

      const dirRes = (await methods["fs.list"]!(request({ path: tmpRoot }, { method: "fs.list" }), context)) as {
        status: string
        isRoot: boolean
        path: string
        entries: Array<{ name: string; path: string; kind: string; childCount?: number }>
      }
      expect(dirRes.status).toBe("completed")
      expect(dirRes.isRoot).toBe(false)
      expect(dirRes.entries.map((e) => e.name)).toEqual(["alpha", "beta", ".local"])
      expect(dirRes.entries[0]?.childCount).toBe(1)
      expect(dirRes.entries[1]?.childCount).toBe(0)
      expect(dirRes.entries[2]?.childCount).toBe(0)
    } finally {
      await rm(tmpRoot, { recursive: true, force: true })
    }
  })

  test("selectLanUploadURLs skips container and virtual bridge interfaces", () => {
    const urls = selectLanUploadURLs(
      {
        lo: [{ address: "127.0.0.1", netmask: "255.0.0.0", family: "IPv4", mac: "00:00:00:00:00:00", internal: true, cidr: "127.0.0.1/8" }],
        docker0: [{ address: "172.17.0.1", netmask: "255.255.0.0", family: "IPv4", mac: "02:42:ac:11:00:01", internal: false, cidr: "172.17.0.1/16" }],
        "br-81cb1b0b2d68": [{ address: "172.21.0.1", netmask: "255.255.0.0", family: "IPv4", mac: "02:42:ac:15:00:01", internal: false, cidr: "172.21.0.1/16" }],
        wlp0s20f3: [{ address: "192.168.11.101", netmask: "255.255.255.0", family: "IPv4", mac: "aa:bb:cc:dd:ee:ff", internal: false, cidr: "192.168.11.101/24" }],
      },
      34733,
      "up_test_1234",
    )
    expect(urls).toEqual(["http://192.168.11.101:34733/upload/up_test_1234"])
  })

  test("delegates selection.list, session.switchModel and session.switchAgent to mtty terminal bridge", async () => {
    const switchedModels: Array<{ paneID: string; modelID: string; variant?: string }> = []
    const switchedAgents: Array<{ paneID: string; agent: string }> = []
    const methods = ControlHostEngine.methods(
      {
        request: async () => ({}),
        command: async () => [],
        admit: async () => ({}),
      },
      {
        mtty: {
          listPanes: async () => [{ sessionID: "mtty:pane1", paneID: "pane1", title: "[终端] shell 1" }],
          readScreen: async () => ({ text: "", truncated: false }),
          sendPrompt: async () => {},
          interrupt: async () => {},
          getSelection: async () => ({
            agents: [{ id: "auto", label: "auto · 自动模式" }],
            models: [
              {
                id: "gemini-4-neon",
                providerID: "Gemini",
                name: "Gemini 4 Neon",
                variants: [{ id: "low" }, { id: "high" }],
              },
            ],
            runtime: { id: "agy", name: "Antigravity (agy)", kind: "terminal", modeLabel: "执行模式" },
            current: { agent: "auto", modelID: "gemini-4-neon", modelName: "Gemini 4 Neon", variant: "high" },
          }),
          switchModel: async (paneID, modelID, variant) => {
            switchedModels.push({ paneID, modelID, variant })
          },
          switchAgent: async (paneID, agent) => {
            switchedAgents.push({ paneID, agent })
          },
        },
      },
    )

    const listed = (await methods["selection.list"]!(
      request({}, { method: "selection.list", sessionID: "mtty:pane1" }),
      context,
    )) as {
      runtime?: { id: string; name: string }
      current?: { modelID?: string; variant?: string }
      models: Array<{ id: string }>
    }
    expect(listed.runtime).toMatchObject({ id: "agy", name: "Antigravity (agy)" })
    expect(listed.current).toMatchObject({ modelID: "gemini-4-neon", variant: "high" })
    expect(listed.models.map((m) => m.id)).toEqual(["gemini-4-neon"])

    await methods["session.switchModel"]!(
      request(
        { model: { id: "gemini-4-neon", providerID: "Gemini", variant: "low" } },
        { method: "session.switchModel", sessionID: "mtty:pane1" },
      ),
      context,
    )
    await methods["session.switchAgent"]!(
      request({ agent: "plan" }, { method: "session.switchAgent", sessionID: "mtty:pane1" }),
      context,
    )
    expect(switchedModels).toEqual([{ paneID: "pane1", modelID: "gemini-4-neon", variant: "low" }])
    expect(switchedAgents).toEqual([{ paneID: "pane1", agent: "plan" }])
  })

  test("exposes pending questions and handles question.reply for mtty and native miao sessions", async () => {
    const mttyReplies: Array<{ paneID: string; requestID: string; answers?: readonly (readonly string[])[]; reject?: boolean }> = []
    const engineCalls: Array<{ method: string; params: unknown }> = []
    const nativeHash = "a".repeat(64)
    const methods = ControlHostEngine.methods(
      {
        request: async (method, params) => {
          engineCalls.push({ method, params })
          if (method === "snapshot") {
            return {
              active_run: "run-1",
              questions: [
                {
                  question_id: "q-native-1",
                  input_hash: nativeHash,
                  input: {
                    questions: [
                      {
                        question: "选择部署目标",
                        multiSelect: false,
                        custom: true,
                        options: [{ label: "生产环境" }, { label: "测试环境" }],
                      },
                    ],
                  },
                },
              ],
            }
          }
          return {}
        },
        command: async () => [],
        admit: async () => ({}),
      },
      {
        mtty: {
          listPanes: async () => [{ sessionID: "mtty:pane1", paneID: "pane1", title: "[终端] agy" }],
          readScreen: async () => ({ text: "", truncated: false }),
          sendPrompt: async () => {},
          interrupt: async () => {},
          listQuestions: async () => [
            {
              id: "agy_q_10",
              step: 10,
              questions: [
                {
                  question: "是否继续？",
                  multiSelect: false,
                  custom: true,
                  options: [{ label: "继续" }, { label: "取消" }],
                },
              ],
            },
          ],
          replyQuestion: async (paneID, input) => {
            mttyReplies.push({ paneID, ...input })
          },
        },
      },
    )

    const mttyPending = (await methods["session.pending"](
      request({}, { method: "session.pending", sessionID: "mtty:pane1" }),
      context,
    )) as { questions: Array<{ id: string }> }
    expect(mttyPending.questions.map((q) => q.id)).toEqual(["agy_q_10"])

    await methods["question.reply"]!(
      request(
        { requestID: "agy_q_10", answers: [["继续"]] },
        { method: "question.reply", sessionID: "mtty:pane1", operationID: "11111111-1111-4111-8111-111111111114" },
      ),
      context,
    )
    expect(mttyReplies).toEqual([{ paneID: "pane1", requestID: "agy_q_10", answers: [["继续"]] }])

    const nativePending = (await methods["session.pending"](
      request({}, { method: "session.pending", sessionID: "ses-native" }),
      context,
    )) as unknown as { questions: Array<{ id: string; questions: Array<{ question: string }> }> }
    expect(nativePending.questions[0]?.id).toBe("q-native-1")
    expect(nativePending.questions[0]?.questions[0]?.question).toBe("选择部署目标")

    await methods["question.reply"]!(
      request(
        { requestID: "q-native-1", answers: [["生产环境"]] },
        { method: "question.reply", sessionID: "ses-native", operationID: "11111111-1111-4111-8111-111111111115" },
      ),
      context,
    )
    expect(engineCalls.find((c) => c.method === "answer_question")?.params).toEqual({
      session_id: "ses-native",
      answer: { question_id: "q-native-1", input_hash: nativeHash, answers: [["生产环境"]] },
    })

    await methods["question.reply"]!(
      request(
        { requestID: "q-native-1", answers: [["生产环境", "仅部署前端"]] },
        { method: "question.reply", sessionID: "ses-native", operationID: "11111111-1111-4111-8111-111111111117" },
      ),
      context,
    )
    expect(engineCalls.filter((c) => c.method === "answer_question").at(-1)?.params).toEqual({
      session_id: "ses-native",
      answer: { question_id: "q-native-1", input_hash: nativeHash, answers: [["生产环境；仅部署前端"]] },
    })

    await methods["question.reply"]!(
      request(
        { requestID: "q-native-1", reject: true },
        { method: "question.reply", sessionID: "ses-native", operationID: "11111111-1111-4111-8111-111111111116" },
      ),
      context,
    )
    expect(engineCalls.find((c) => c.method === "reject_question")?.params).toEqual({
      session_id: "ses-native",
      rejection: { question_id: "q-native-1", input_hash: nativeHash },
    })
  })

  test("falls back to creating a native miao session when mtty pane.new is unavailable without spawning a duplicate tab", async () => {
    const renamed: Array<{ session_id: string; title: string }> = []
    const created: Array<{ id: string; projectID: string }> = []
    const opened: Array<{ id: string; cwd: string }> = []
    const methods = ControlHostEngine.methods(
      {
        request: async (method, params) => {
          if (method === "rename") renamed.push(params as { session_id: string; title: string })
          return { accepted: true }
        },
        command: async () => [],
        admit: async () => ({}),
      },
      {
        mtty: {
          listPanes: async () => [{ sessionID: "mtty:pane1", paneID: "pane1", title: "[终端] shell 1" }],
          readScreen: async () => ({ text: "", truncated: false }),
          sendPrompt: async () => {},
          interrupt: async () => {},
          createPane: async () => undefined,
          openSession: async (id, cwd) => {
            opened.push({ id, cwd })
          },
        },
        onSessionCreated: (id, projectID) => created.push({ id, projectID }),
      },
    )
    const res = (await methods["session.create"]!(
      request(
        { kind: "terminal", directoryID: "/home/dingzg/.local" },
        { method: "session.create", projectID: "mtty", operationID: "33333333-3333-4333-8333-333333333333" },
      ),
      context,
    )) as { status: string; data: { id: string; title: string; projectID: string; active: boolean } }
    expect(res.status).toBe("completed")
    expect(res.data.id.startsWith("ses_")).toBe(true)
    expect(res.data.projectID).toBe("/home/dingzg/.local")
    expect(res.data.title).toBe(".local")
    expect(res.data.active).toBe(true)
    expect(renamed).toEqual([{ session_id: res.data.id, title: ".local" }])
    expect(created).toEqual([{ id: res.data.id, projectID: "/home/dingzg/.local" }])
    expect(opened).toEqual([])
  })

  test("session.remove closes mtty panes and supports closeOnly for miao sessions hosted in mtty", async () => {
    const closedPanes: string[] = []
    const removedSessions: string[] = []
    const methods = ControlHostEngine.methods(
      {
        request: async (method, params) => {
          if (method === "remove") removedSessions.push(String((params as { session_id: string }).session_id))
          return {}
        },
        command: async (method) => {
          if (method === "session_catalog") {
            return [{ session_id: "ses_hosted", title: "Hosted Miao", location: "/repo", updated_at_ms: 1000 }]
          }
          return []
        },
        admit: async () => ({}),
      },
      {
        mtty: {
          listPanes: async () => [
            { sessionID: "mtty:pane1", paneID: "pane1", title: "[终端] agy" },
            { sessionID: "mtty:pane2", paneID: "pane2", title: "[终端] Hosted Miao", rawTitle: "Hosted Miao", miaoSessionID: "ses_hosted" },
          ],
          readScreen: async () => ({ text: "", truncated: false }),
          sendPrompt: async () => {},
          interrupt: async () => {},
          closePane: async (paneID) => {
            closedPanes.push(paneID)
          },
        },
      },
    )

    const caps = (await methods.capabilities!(request({}, { method: "capabilities" }), context)) as {
      terminalClose?: boolean
    }
    expect(caps.terminalClose).toBe(true)

    const closeTerminal = await methods["session.remove"]!(
      request({}, { method: "session.remove", sessionID: "mtty:pane1", operationID: "44444444-4444-4444-8444-444444444441" }),
      context,
    )
    expect(closeTerminal).toEqual({ status: "completed" })
    expect(closedPanes).toEqual(["pane1"])
    expect(removedSessions).toEqual([])

    const closeOnlyMiao = await methods["session.remove"]!(
      request(
        { closeOnly: true },
        { method: "session.remove", sessionID: "ses_hosted", operationID: "44444444-4444-4444-8444-444444444442" },
      ),
      context,
    )
    expect(closeOnlyMiao).toEqual({ status: "completed" })
    expect(closedPanes).toEqual(["pane1", "pane2"])
    expect(removedSessions).toEqual([])

    const deleteMiao = await methods["session.remove"]!(
      request({}, { method: "session.remove", sessionID: "ses_hosted", operationID: "44444444-4444-4444-8444-444444444443" }),
      context,
    )
    expect(deleteMiao).toEqual({ status: "completed" })
    expect(closedPanes).toEqual(["pane1", "pane2", "pane2"])
    expect(removedSessions).toEqual(["ses_hosted"])
  })

  test("session.prompt immediately marks mtty pane busy and clears once a new assistant turn arrives or interrupted", async () => {
    let turns: MttyBridge.TranscriptTurn[] = [
      { step: 1, role: "user", text: "hi", timestamp: 1000 },
      { step: 2, role: "assistant", text: "hello", timestamp: 1001 },
    ]
    const methods = ControlHostEngine.methods(
      {
        request: async () => ({}),
        command: async () => [],
        admit: async () => ({}),
      },
      {
        mtty: {
          listPanes: async () => [{ sessionID: "mtty:pane1", paneID: "pane1", title: "[终端] agy" }],
          readScreen: async () => ({ text: "", truncated: false }),
          readTranscript: async () => ({
            id: "conv-1",
            turns,
          }),
          sendPrompt: async () => {},
          interrupt: async () => {},
        },
      },
    )

    // Seed baseline state (idle after step 2).
    await methods["session.events"]!(request({ after: 0, limit: 100 }, { method: "session.events", sessionID: "mtty:pane1" }), context)
    const idlePending = (await methods["session.pending"]!(
      request({}, { method: "session.pending", sessionID: "mtty:pane1" }),
      context,
    )) as { execution: { type: string } }
    expect(idlePending.execution.type).toBe("idle")

    // Submitting a prompt immediately switches execution to running + optimistic activity.
    await methods["session.prompt"]!(
      request(
        { text: "check logs", delivery: "steer" },
        { method: "session.prompt", sessionID: "mtty:pane1", operationID: "55555555-5555-4555-8555-555555555551" },
      ),
      context,
    )
    const runningPending = (await methods["session.pending"]!(
      request({}, { method: "session.pending", sessionID: "mtty:pane1" }),
      context,
    )) as { execution: { type: string } }
    expect(runningPending.execution.type).toBe("running")

    const eventsAfterSubmit = (await methods["session.events"]!(
      request({ after: 0, limit: 100 }, { method: "session.events", sessionID: "mtty:pane1" }),
      context,
    )) as { live?: { parts: Array<{ text: string }> } }
    expect(eventsAfterSubmit.live?.parts[0]?.text).toBe("已收到，正在处理…")

    // Once a new assistant reply arrives, optimistic activity clears cleanly.
    turns = [
      ...turns,
      { step: 3, role: "user", text: "check logs", timestamp: 2000 },
      { step: 4, role: "assistant", text: "all clear", timestamp: 2001 },
    ]
    const eventsAfterReply = (await methods["session.events"]!(
      request({ after: 0, limit: 100 }, { method: "session.events", sessionID: "mtty:pane1" }),
      context,
    )) as { live?: { parts: Array<{ text: string }> } }
    expect(eventsAfterReply.live).toBeUndefined()
  })

  test("session.events supports tail-first loading and reverse before pagination on turn boundaries", async () => {
    const turns: MttyBridge.TranscriptTurn[] = []
    for (let i = 1; i <= 12; i += 1) {
      turns.push({ step: i * 2 - 1, role: "user", text: `user-${i}`, timestamp: 1000 + i * 2 })
      turns.push({ step: i * 2, role: "assistant", text: `reply-${i}`, timestamp: 1000 + i * 2 + 1 })
    }
    const methods = ControlHostEngine.methods(
      {
        request: async () => ({}),
        command: async () => [],
        admit: async () => ({}),
      },
      {
        mtty: {
          listPanes: async () => [{ sessionID: "mtty:pane1", paneID: "pane1", title: "[终端] agy" }],
          readScreen: async () => ({ text: "", truncated: false }),
          readTranscript: async () => ({
            id: "conv-tail",
            title: "Long Chat",
            turns,
          }),
          sendPrompt: async () => {},
          interrupt: async () => {},
        },
      },
    )

    // Limit 15 events: header (1) + ~2-3 latest turns (each user=1 event, assistant=4 events).
    const tailPage = (await methods["session.events"]!(
      request({ after: 0, limit: 15, tail: true }, { method: "session.events", sessionID: "mtty:pane1" }),
      context,
    )) as {
      data: Array<{ type: string; durable: { seq: number }; data: Record<string, unknown> }>
      cursor: number
      hasMore: boolean
      hasEarlier?: boolean
      oldestSeq?: number
    }
    expect(tailPage.hasMore).toBe(false)
    expect(tailPage.hasEarlier).toBe(true)
    expect(tailPage.oldestSeq).toBeDefined()
    expect(tailPage.data[0]?.type).toBe("session.next.info.updated")
    // Latest assistant turn (reply-12) must be present in the very first tail response.
    const tailTexts = tailPage.data.map((ev) => ev.data.text).filter(Boolean)
    expect(tailTexts).toContain("reply-12")
    expect(tailTexts).not.toContain("reply-1")

    // Walk backwards from newest to oldest via `before: oldestSeq` until reaching turn 1.
    const seenReplies = [...tailTexts]
    let cursorBefore = tailPage.oldestSeq
    let hasEarlier = tailPage.hasEarlier
    let guardSteps = 0
    while (hasEarlier && cursorBefore && guardSteps < 20) {
      guardSteps += 1
      const earlier = (await methods["session.events"]!(
        request({ before: cursorBefore, limit: 15 }, { method: "session.events", sessionID: "mtty:pane1" }),
        context,
      )) as {
        data: Array<{ type: string; durable: { seq: number }; data: Record<string, unknown> }>
        hasMore: boolean
        hasEarlier?: boolean
        oldestSeq?: number
      }
      expect(earlier.hasMore).toBe(false)
      expect(earlier.data.length).toBeGreaterThan(0)
      expect(earlier.data.every((ev) => ev.durable.seq < cursorBefore!)).toBe(true)
      // Must start on a clean turn boundary (never mid-assistant-step).
      expect(["session.next.prompted", "session.next.step.started"]).toContain(earlier.data[0]!.type)
      seenReplies.push(...earlier.data.map((ev) => ev.data.text).filter(Boolean))
      cursorBefore = earlier.oldestSeq
      hasEarlier = earlier.hasEarlier
    }
    expect(hasEarlier).toBe(false)
    expect(seenReplies).toContain("reply-1")
    expect(seenReplies.length).toBe(12)
  })

  test("boundedTailPage preserves step.started when a single assistant turn exceeds event limit", async () => {
    const toolParts = Array.from({ length: 30 }, (_, i) => ({
      type: "tool_use",
      id: `call_${i}`,
      name: "bash",
      input: { command: `echo ${i}` },
    }))
    const methods = ControlHostEngine.methods({
      request: async (method) => {
        if (method !== "snapshot") return {}
        return {
          title: "Heavy Turn Session",
          messages: [
            { seq: 1, role: "user", content: [{ type: "text", text: "earliest prompt" }] },
            {
              seq: 2,
              role: "assistant",
              content: [...toolParts, { type: "text", text: "final answer" }],
            },
          ],
        }
      },
      command: async () => [],
      admit: async () => ({}),
    })

    const tailPage = (await methods["session.events"]!(
      request({ after: 0, limit: 20, tail: true }, { method: "session.events", sessionID: "ses_heavy" }),
      context,
    )) as {
      data: Array<{ type: string; durable: { seq: number }; data: Record<string, unknown> }>
      hasEarlier?: boolean
      oldestSeq?: number
    }
    expect(tailPage.data.length).toBeLessThanOrEqual(20)
    const bodyEvents = tailPage.data.filter(
      (ev) => ev.type !== "session.next.created" && ev.type !== "session.next.info.updated",
    )
    expect(bodyEvents[0]?.type).toBe("session.next.step.started")
    expect(tailPage.hasEarlier).toBe(true)
    expect(tailPage.oldestSeq).toBe(bodyEvents[0]?.durable.seq)

    const earlierPage = (await methods["session.events"]!(
      request({ before: tailPage.oldestSeq, limit: 20 }, { method: "session.events", sessionID: "ses_heavy" }),
      context,
    )) as {
      data: Array<{ type: string; durable: { seq: number }; data: Record<string, unknown> }>
      hasEarlier?: boolean
    }
    expect(earlierPage.hasEarlier).toBe(false)
    expect(earlierPage.data.some((ev) => ev.type === "session.next.prompted")).toBe(true)
  })

  test("projects Desktop write_file and relative backtick deliverables onto final assistant step.ended files", async () => {
    const methods = ControlHostEngine.methods(
      {
        request: async (method) => {
          if (method !== "snapshot") return {}
          return {
            title: "测试文件发送",
            location: "D:\\workspace\\demo",
            messages: [
              { seq: 1, role: "user", content: [{ type: "text", text: "给我随便生成一个md文件发给我" }] },
              {
                seq: 2,
                role: "assistant",
                content: [
                  {
                    type: "tool_use",
                    id: "call_write_1",
                    name: "write_file",
                    input: { path: "测试文档.md", content: "# Hello" },
                  },
                ],
              },
              {
                seq: 3,
                role: "user",
                content: [{ type: "tool_result", tool_use_id: "call_write_1", content: "{\"ok\":true}" }],
              },
              {
                seq: 4,
                role: "assistant",
                content: [
                  {
                    type: "text",
                    text: "文件已生成：`测试文档.md`，并附带 `notes/summary.pdf`。",
                  },
                ],
              },
            ],
          }
        },
        command: async () => [],
        admit: async () => ({}),
      },
      { desktopMode: true },
    )

    const page = (await methods["session.events"]!(
      request({ after: 0, limit: 100 }, { method: "session.events", sessionID: "ses_desktop_file" }),
      context,
    )) as {
      data: Array<{ type: string; data: Record<string, unknown> }>
    }
    const toolSuccess = page.data.find((ev) => ev.type === "session.next.tool.success")
    expect(toolSuccess?.data.outputPaths).toEqual(["D:\\workspace\\demo\\测试文档.md"])

    const stepEnds = page.data.filter((ev) => ev.type === "session.next.step.ended")
    expect(stepEnds.length).toBe(2)
    expect(stepEnds[0]?.data.files).toBeUndefined()
    expect(stepEnds[1]?.data.files).toEqual([
      "D:\\workspace\\demo\\测试文档.md",
      "D:\\workspace\\demo\\notes\\summary.pdf",
    ])
  })

  test("normalizes pending approvals, handles permission.reply, auto-selects Desktop model, and surfaces run failures", async () => {
    const engineCalls: Array<{ method: string; params: unknown }> = []
    let approvalResolved = false
    const pendingApproval = {
      request_id: "apr_1",
      session_id: "ses_desk",
      run_id: "run_1",
      call_id: "call_1",
      tool: "bash",
      resource: "D:\\workspace",
      input: { command: "rm test.txt" },
      input_hash: "hash_1",
      policy_revision: "rev_1",
      matcher: { kind: "tool", value: "bash" },
    }
    const methods = ControlHostEngine.methods(
      {
        request: async (method, params) => {
          engineCalls.push({ method, params })
          if (method === "snapshot") {
            const p = params as { session_id?: string }
            if (p.session_id === "ses_existing") {
              return {
                model_selection: { protocol: "openai", model: "deepseek-chat", route_id: "miao/deepseek-chat" },
              }
            }
            if (p.session_id === "ses_failed") {
              return {
                cursor: 5,
                active_run: null,
                approvals: [],
                questions: [],
                pending: [],
              }
            }
            return {
              cursor: 3,
              active_run: approvalResolved ? null : "run_1",
              approvals: approvalResolved ? [] : [pendingApproval],
              questions: [],
              pending: [],
            }
          }
          if (method === "events") {
            return [
              { seq: 3, kind: "input.promoted", data: { prompt: "hello" } },
              { seq: 4, kind: "run.started", data: {} },
              { seq: 5, kind: "run.finished", data: { reason: "failed", message: "API quota exceeded" } },
            ]
          }
          if (method === "approve" || method === "approve_persistent") {
            approvalResolved = true
            return { accepted: true }
          }
          return { accepted: true }
        },
        command: async (method) => {
          if (method === "session_catalog") {
            return [{ session_id: "ses_existing", updated_at_ms: 9999, location: "D:\\workspace" }]
          }
          if (method === "model_catalog") {
            return [{ id: "miao/deepseek-chat", protocol: "openai", model: "deepseek-chat", name: "DeepSeek" }]
          }
          return []
        },
        admit: async (input) => {
          engineCalls.push({ method: "admit", params: input })
          return { admitted_seq: 1 }
        },
      },
      { desktopMode: true },
    )

    // 1. session.pending normalizes request_id/tool/resource into id/action/resources for mobile UI.
    const pendingRes = (await methods["session.pending"]!(
      request({}, { method: "session.pending", sessionID: "ses_desk" }),
      context,
    )) as { permissions: Array<Record<string, unknown>> }
    expect(pendingRes.permissions).toHaveLength(1)
    expect(pendingRes.permissions[0]).toMatchObject({
      id: "apr_1",
      action: "bash",
      resources: ["D:\\workspace", "rm test.txt"],
    })

    // 2. permission.reply forwards approve_persistent on "always" with exact approval binding.
    await methods["permission.reply"]!(
      request({ requestID: "apr_1", reply: "always" }, { method: "permission.reply", sessionID: "ses_desk" }),
      context,
    )
    const approveCall = engineCalls.find((c) => c.method === "approve_persistent")
    expect(approveCall?.params).toEqual({
      session_id: "ses_desk",
      response: {
        request_id: "apr_1",
        input_hash: "hash_1",
        policy_revision: "rev_1",
        decision: "allow",
        matcher: { kind: "tool", value: "bash" },
      },
    })

    // 3. session.prompt auto-selects a valid Desktop model before calling admit on an unbound session.
    await methods["session.prompt"]!(
      request({ text: "hello" }, { method: "session.prompt", sessionID: "ses_desk" }),
      context,
    )
    const selectIdx = engineCalls.findIndex((c) => c.method === "select_model")
    const admitIdx = engineCalls.findIndex((c) => c.method === "admit")
    expect(selectIdx).toBeGreaterThanOrEqual(0)
    expect(admitIdx).toBeGreaterThan(selectIdx)
    expect(engineCalls[selectIdx]?.params).toEqual({
      session_id: "ses_desk",
      binding: { protocol: "openai", model: "deepseek-chat", route_id: "miao/deepseek-chat" },
    })

    // 4. session.pending surfaces trailing run failure message so mobile never silently drops errors.
    const failedPending = (await methods["session.pending"]!(
      request({}, { method: "session.pending", sessionID: "ses_failed" }),
      context,
    )) as { lastError?: { seq: number; message: string } }
    expect(failedPending.lastError).toEqual({ seq: 5, message: "API quota exceeded" })
  })

  test("fs.download supports stat, E2EE chunk reads, and Bearer-protected LAN direct downloads", async () => {
    const dir = await mkdtemp(path.join(os.tmpdir(), "miao-download-test-"))
    const filePath = path.join(dir, "demo report.txt")
    const payloadBytes = Buffer.from("Hello remote preview! ".repeat(400), "utf8")
    await writeFile(filePath, payloadBytes)

    const methods = ControlHostEngine.methods(
      {
        request: async () => ({}),
        command: async () => [],
        admit: async () => ({}),
      },
      { directUploadHost: "127.0.0.1" },
    )

    try {
      // 1. stat normalizes file:// URLs and #L ranges and inlines small files (<= 32 KiB)
      const encodedUrl = `file://${encodeURI(filePath)}#L1-L10`
      const statRes = (await methods["fs.download"]!(
        request({ action: "stat", path: encodedUrl }, { method: "fs.download" }),
        context,
      )) as {
        exists: boolean
        isFile?: boolean
        name?: string
        size?: number
        mtimeMs?: number
        mimeType?: string
        path?: string
        inlineData?: string
      }
      expect(statRes.exists).toBe(true)
      expect(statRes.isFile).toBe(true)
      expect(statRes.name).toBe("demo report.txt")
      expect(statRes.size).toBe(payloadBytes.length)
      expect(statRes.mtimeMs).toBeGreaterThan(0)
      expect(statRes.mimeType).toBe("text/plain; charset=utf-8")
      expect(statRes.path).toBe(filePath)
      expect(Buffer.from(statRes.inlineData ?? "", "base64").equals(payloadBytes)).toBe(true)

      // 2. stat on directory returns isFile: false; stat on missing path returns exists: false
      const dirStat = (await methods["fs.download"]!(
        request({ action: "stat", path: dir }, { method: "fs.download" }),
        context,
      )) as { exists: boolean; isFile?: boolean }
      expect(dirStat.exists).toBe(true)
      expect(dirStat.isFile).toBe(false)

      const missingStat = (await methods["fs.download"]!(
        request({ action: "stat", path: path.join(dir, "nope.pdf") }, { method: "fs.download" }),
        context,
      )) as { exists: boolean }
      expect(missingStat.exists).toBe(false)

      // 3. chunk reads the full file across multiple small chunks cleanly
      const collected: Buffer[] = []
      let offset = 0
      let eof = false
      while (!eof) {
        const chunkRes = (await methods["fs.download"]!(
          request({ action: "chunk", path: filePath, offset, length: 1024 }, { method: "fs.download" }),
          context,
        )) as { data: string; bytesRead: number; eof: boolean }
        const buf = Buffer.from(chunkRes.data, "base64")
        expect(buf.length).toBe(chunkRes.bytesRead)
        collected.push(buf)
        offset += chunkRes.bytesRead
        eof = chunkRes.eof
      }
      expect(Buffer.concat(collected).equals(payloadBytes)).toBe(true)

      // 4. init returns metadata and a LAN direct download ticket when available
      const initRes = (await methods["fs.download"]!(
        request({ action: "init", path: filePath }, { method: "fs.download" }),
        context,
      )) as {
        path: string
        name: string
        size: number
        mimeType: string
        chunkBytes: number
        direct?: { urls: string[]; token: string; expiresAt: number }
      }
      expect(initRes.path).toBe(filePath)
      expect(initRes.size).toBe(payloadBytes.length)
      expect(initRes.chunkBytes).toBeGreaterThanOrEqual(4096)
      if (initRes.direct && initRes.direct.urls.length > 0) {
        const targetUrl = initRes.direct.urls[0]!
        const badRes = await fetch(targetUrl, {
          headers: { Authorization: "Bearer wrong-token" },
        })
        expect(badRes.status).toBe(401)

        const okRes = await fetch(targetUrl, {
          headers: { Authorization: `Bearer ${initRes.direct.token}` },
        })
        expect(okRes.status).toBe(200)
        const downloaded = Buffer.from(await okRes.arrayBuffer())
        expect(downloaded.equals(payloadBytes)).toBe(true)
      }
    } finally {
      await rm(dir, { recursive: true, force: true })
    }
  })

  test("mtty transcript events stay strictly monotonic when live activity precedes user or assistant turns", async () => {
    let transcript: MttyBridge.TranscriptSnapshot = {
      id: "conv-monotonic",
      title: "Resume Memory Check",
      turns: [
        { step: 0, role: "user", text: "hi", timestamp: 1_700_000_000_000 },
        { step: 1, role: "assistant", text: "hello", timestamp: 1_700_000_001_000 },
        { step: 2, role: "user", text: "check page", timestamp: 1_700_000_002_000 },
      ],
    }
    const mtty: MttyBridge.Client = {
      listPanes: async () => [{ sessionID: "mtty:pane5", paneID: "pane5", title: "[终端] Resume Memory Check" }],
      readScreen: async () => ({ text: "", truncated: false }),
      readTranscript: async () => transcript,
      sendPrompt: async () => {},
      interrupt: async () => {},
    }
    const { engine } = fixture({ session_catalog: () => rows })
    const methods = ControlHostEngine.methods(engine, { mtty, runtimeID: "runtime-test-mono" })

    const seenIDs = new Set<string>()
    let cursor = 0
    const collect = async (tail = false) => {
      const page = (await methods["session.events"]!(
        request(
          tail ? { after: 0, tail: true, limit: 100 } : { after: cursor, limit: 100, waitMs: 20 },
          { method: "session.events", sessionID: "mtty:pane5" },
        ),
        context,
      )) as {
        data: Array<{ type: string; durable: { seq: number }; data: Record<string, unknown> }>
        cursor: number
        live?: { messageID: string; parts: Array<{ text: string }> }
      }
      for (const event of page.data) {
        expect(event.durable.seq).toBeGreaterThan(cursor)
        cursor = event.durable.seq
        if (event.type === "session.next.prompted" || event.type === "session.next.step.started") {
          const id = String(event.data.messageID ?? event.data.assistantMessageID ?? "")
          expect(seenIDs.has(id)).toBe(false)
          seenIDs.add(id)
        }
      }
      return page
    }

    // 1. Initial tail sync
    const initial = await collect(true)
    expect(initial.data.some((e) => e.data.messageID === "agy_u_2")).toBe(true)

    // 2. Submit prompt -> submit grace opens live bubble BEFORE step 9 user turn is written
    await methods["session.prompt"]!(
      request({ text: "你好 我在测试" }, { method: "session.prompt", sessionID: "mtty:pane5" }),
      context,
    )
    const grace = await collect()
    expect(grace.live?.parts[0]?.text).toBe("已收到，正在处理…")

    // 3. agy writes user step 9 and begins thinking on step 10 (same step as upcoming reply!)
    transcript = {
      ...transcript,
      turns: [...transcript.turns, { step: 9, role: "user", text: "你好 我在测试", timestamp: 1_700_000_010_000 }],
      activity: "正在思考分析…",
      activityStep: 10,
    }
    const thinking = await collect()
    expect(thinking.data.some((e) => e.type === "session.next.prompted" && e.data.messageID === "agy_u_9")).toBe(true)
    expect(thinking.live?.messageID).toBe("agy_live_10")

    // 4. Step 10 assistant reply finishes -> MUST still arrive after agy_live_10!
    transcript = {
      ...transcript,
      turns: [
        ...transcript.turns,
        { step: 10, role: "assistant", text: "你好！收到，一切正常", timestamp: 1_700_000_012_000 },
      ],
      activity: undefined,
      activityStep: undefined,
    }
    const replied = await collect()
    expect(replied.live).toBeUndefined()
    const endedText = replied.data.find(
      (e) => e.type === "session.next.text.ended" && e.data.assistantMessageID === "agy_a_10",
    )
    expect(endedText?.data.text).toBe("你好！收到，一切正常")
    const closedLive = replied.data.find(
      (e) => e.type === "session.next.step.ended" && e.data.assistantMessageID === "agy_live_10",
    )
    expect(closedLive?.data.finish).toBe("cancelled")
    // Live close precedes assistant reply so every step group stays contiguous.
    expect(closedLive!.durable.seq).toBeLessThan(endedText!.durable.seq)

    // 5. Follow-up turn starting at step 11 where grace uses step 11 before user step 11 arrives
    await methods["session.prompt"]!(
      request({ text: "第二条" }, { method: "session.prompt", sessionID: "mtty:pane5" }),
      context,
    )
    await collect()
    transcript = {
      ...transcript,
      turns: [
        ...transcript.turns,
        { step: 11, role: "user", text: "第二条", timestamp: 1_700_000_020_000 },
        { step: 12, role: "assistant", text: "第二条回复", timestamp: 1_700_000_021_000 },
      ],
      activity: undefined,
      activityStep: undefined,
    }
    const second = await collect()
    expect(second.data.some((e) => e.type === "session.next.prompted" && e.data.messageID === "agy_u_11")).toBe(true)
    expect(
      second.data.find((e) => e.type === "session.next.text.ended" && e.data.assistantMessageID === "agy_a_12")?.data
        .text,
    ).toBe("第二条回复")
  })

  test("mtty transcript keeps running indicator alive while trailing recent user turn awaits reply", async () => {
    const now = Date.now()
    let turns: MttyBridge.TranscriptTurn[] = [
      { step: 1, role: "user", text: "first", timestamp: now - 10_000 },
      { step: 2, role: "assistant", text: "done", timestamp: now - 8_000 },
      { step: 3, role: "user", text: "still thinking?", timestamp: now - 2_000 },
    ]
    const methods = ControlHostEngine.methods(
      {
        request: async () => ({}),
        command: async () => [],
        admit: async () => ({}),
      },
      {
        mtty: {
          listPanes: async () => [{ sessionID: "mtty:pane9", paneID: "pane9", title: "[终端] agy" }],
          readScreen: async () => ({ text: "", truncated: false }),
          readTranscript: async () => ({
            id: "conv-awaiting",
            title: "Awaiting Reply",
            turns,
          }),
          sendPrompt: async () => {},
          interrupt: async () => {},
        },
      },
    )

    const waitingEvents = (await methods["session.events"]!(
      request({ after: 0, limit: 100 }, { method: "session.events", sessionID: "mtty:pane9" }),
      context,
    )) as { live?: { parts: Array<{ text: string }> } }
    expect(waitingEvents.live?.parts[0]?.text).toBe("正在思考…")

    const pendingWaiting = (await methods["session.pending"]!(
      request({}, { method: "session.pending", sessionID: "mtty:pane9" }),
      context,
    )) as { execution: { type: string } }
    expect(pendingWaiting.execution.type).toBe("running")

    turns = [...turns, { step: 4, role: "assistant", text: "here is the answer", timestamp: now }]
    const doneEvents = (await methods["session.events"]!(
      request({ after: 0, limit: 100 }, { method: "session.events", sessionID: "mtty:pane9" }),
      context,
    )) as { live?: { parts: Array<{ text: string }> } }
    expect(doneEvents.live).toBeUndefined()
  })

  test("desktopMode exposes actual Desktop sessions as active without mtty panes and supports session.create", async () => {
    const renamed: Array<{ session_id: string; title: string }> = []
    const methods = ControlHostEngine.methods(
      {
        request: async (method, params) => {
          if (method === "rename" && params && typeof params === "object") {
            const p = params as { session_id: string; title: string }
            renamed.push(p)
            return { ok: true }
          }
          return {}
        },
        command: async (method) => {
          if (method === "session_catalog") {
            return [
              { session_id: "ses_older", title: "旧桌面会话", location: "/work/app", updated_at_ms: 1000, active_run: null },
              { session_id: "ses_newer", title: "最新桌面会话", location: null, updated_at_ms: 3000, active_run: null },
              { session_id: "ses_archived", title: "已归档会话", location: "/work/app", updated_at_ms: 4000, archived_at_ms: 4001 },
              { session_id: "ses_subagent", title: "子代理", location: "/work/app", updated_at_ms: 5000, parent_session_id: "ses_newer" },
            ]
          }
          return []
        },
        admit: async () => ({}),
      },
      {
        desktopMode: true,
        runtimeID: "desktop-runtime-01",
      },
    )

    const desktopGrantContext = {
      ...context,
      grant: {
        ...context.grant,
        projectIDs: ["/work/app", "default"],
        sessionIDs: [],
      },
    }

    const listed = (await methods["session.list"]!(request({}), desktopGrantContext)) as {
      data: Array<{ id: string; title: string; projectID: string; active: boolean }>
    }
    expect(listed.data.map((s) => ({ id: s.id, projectID: s.projectID, active: s.active }))).toEqual([
      { id: "ses_newer", projectID: "default", active: true },
      { id: "ses_older", projectID: "/work/app", active: true },
      { id: "ses_archived", projectID: "/work/app", active: false },
    ])

    const created = (await methods["session.create"]!(
      request(
        { kind: "miao", directoryID: "" },
        { method: "session.create", projectID: "default", operationID: "44444444-4444-4444-8444-444444444444" },
      ),
      desktopGrantContext,
    )) as { status: string; data: { id: string; active: boolean } }
    expect(created.status).toBe("completed")
    expect(created.data.id.startsWith("ses_")).toBe(true)
    expect(created.data.active).toBe(true)
    expect(renamed).toHaveLength(1)
  })
})

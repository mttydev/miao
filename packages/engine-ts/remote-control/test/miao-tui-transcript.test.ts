import { Database } from "bun:sqlite"
import { afterEach, describe, expect, test } from "bun:test"
import { mkdtemp, rm } from "node:fs/promises"
import os from "node:os"
import path from "node:path"
import { MttyBridge } from "../src/mtty-bridge"

const tempDirs: string[] = []

afterEach(async () => {
  while (tempDirs.length > 0) {
    const dir = tempDirs.pop()!
    await rm(dir, { recursive: true, force: true }).catch(() => {})
  }
})

function createMockMiaoEngineDb(dbPath: string) {
  const db = new Database(dbPath)
  db.exec(`
    CREATE TABLE engine_session (
      id TEXT PRIMARY KEY,
      title TEXT,
      updated_at_ms INTEGER
    );
    CREATE TABLE engine_event (
      session_id TEXT NOT NULL,
      seq INTEGER NOT NULL,
      kind TEXT NOT NULL,
      data TEXT NOT NULL,
      recorded_at_ms INTEGER NOT NULL
    );
  `)
  return db
}

describe("miao TUI structured transcript reader", () => {
  test("reads user prompts, final assistant text (skipping reasoning/tool blobs), and running state from miao-engine DB", async () => {
    const dir = await mkdtemp(path.join(os.tmpdir(), "miao-tui-db-"))
    tempDirs.push(dir)
    const dbPath = path.join(dir, "21b80725.db")
    const db = createMockMiaoEngineDb(dbPath)
    db.query("INSERT INTO engine_session(id, title, updated_at_ms) VALUES(?, ?, ?)").run(
      "ses_test_1",
      "测试",
      1798267874847,
    )
    const insert = db.query(
      "INSERT INTO engine_event(session_id, seq, kind, data, recorded_at_ms) VALUES(?, ?, ?, ?, ?)",
    )
    insert.run(
      "ses_test_1",
      6,
      "input.promoted",
      JSON.stringify({ prompt: "测试\n[附件已保存到电脑: C:\\Users\\dingz\\.local\\share\\miao\\uploads\\up_a4876cf4d4e0438bbdcbe57da0e7813f\\图片 1.jpg]" }),
      1798267872007,
    )
    insert.run("ses_test_1", 7, "run.started", JSON.stringify({ run_id: "run_1" }), 1798267872007)
    insert.run("ses_test_1", 16, "tool.planned", JSON.stringify({ name: "read_image" }), 1798267873000)
    insert.run(
      "ses_test_1",
      17,
      "message.committed",
      JSON.stringify({
        content: [
          { type: "reasoning", text: "Internal thinking that should not become a chat bubble." },
          { type: "tool_use", name: "read_image", input: { path: "img.jpg" } },
        ],
      }),
      1798267873348,
    )
    insert.run(
      "ses_test_1",
      22,
      "message.committed",
      JSON.stringify({
        content: [{ type: "tool_result", content: '{"bytes":134733}' }],
      }),
      1798267873362,
    )
    insert.run(
      "ses_test_1",
      28,
      "message.committed",
      JSON.stringify({
        content: [
          { type: "reasoning", text: "Respond concisely." },
          { type: "text", text: "图片已收到，我能看到：这是 Antigravity CLI 1.5.28 的终端截图。测试通过！" },
        ],
      }),
      1798267874838,
    )
    insert.run("ses_test_1", 31, "run.finished", JSON.stringify({ reason: "completed" }), 1798267874846)
    db.close()

    const screen = [
      "miao v0.5.47",
      "C:\\Windows\\System32",
      "> 测试",
      "> [附件已保存到电脑: C:\\Users\\dingz\\.local\\share\\miao\\uploads\\up_a4876cf4d4e0438bbdcbe57da0e7813f\\图片 1.jpg]",
      "✓ assistant",
      "图片已收到，我能看到：这是 Antigravity CLI 1.5.28 的终端截图。测试通过！",
      "| 随便问…",
    ].join("\n")

    const matched = await MttyBridge.resolveMiaoTranscriptFromStorage(dir, {
      plainScreen: screen,
      rawTitle: "miao",
    })
    expect(matched?.id).toBe("ses_test_1")
    expect(matched?.source).toBe("miao")
    expect(matched?.title).toBe("测试")
    expect(matched?.settled).toBe(true)
    expect(matched?.activity).toBeUndefined()
    expect(matched?.turns.length).toBe(2)
    expect(matched?.turns[0]?.role).toBe("user")
    expect(matched?.turns[1]).toMatchObject({
      role: "assistant",
      text: "图片已收到，我能看到：这是 Antigravity CLI 1.5.28 的终端截图。测试通过！",
    })

    // Fresh empty miao welcome screen must not hijack an old session
    const emptyMatched = await MttyBridge.resolveMiaoTranscriptFromStorage(dir, {
      plainScreen: "miao v0.5.47\nC:\\Windows\\System32\n| 随便问…",
      rawTitle: "miao",
    })
    expect(emptyMatched).toBeUndefined()
  })

  test("reports live tool activity when a miao TUI run has not finished yet", async () => {
    const dir = await mkdtemp(path.join(os.tmpdir(), "miao-tui-live-"))
    tempDirs.push(dir)
    const dbPath = path.join(dir, "live.db")
    const db = createMockMiaoEngineDb(dbPath)
    db.query("INSERT INTO engine_session(id, title, updated_at_ms) VALUES(?, ?, ?)").run(
      "ses_live",
      "排查中",
      1798268000000,
    )
    const insert = db.query(
      "INSERT INTO engine_event(session_id, seq, kind, data, recorded_at_ms) VALUES(?, ?, ?, ?, ?)",
    )
    insert.run("ses_live", 1, "input.promoted", JSON.stringify({ prompt: "帮我查下日志" }), 1798268000001)
    insert.run("ses_live", 2, "run.started", JSON.stringify({ run_id: "r1" }), 1798268000002)
    insert.run("ses_live", 3, "tool.planned", JSON.stringify({ name: "bash" }), 1798268000003)
    db.close()

    const snap = MttyBridge.readMiaoEngineTranscript(dbPath, "ses_live")
    expect(snap?.settled).toBe(false)
    expect(snap?.activity).toBe("正在调用 bash…")
    expect(snap?.activityStep).toBe(2)
  })
})

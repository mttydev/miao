import { describe, expect, test } from "bun:test"
import type { EngineEvent } from "@miao/app"
import { deriveSessionView } from "./events"

const ev = (seq: number, kind: string, data: Record<string, unknown> = {}): EngineEvent => ({
  session_id: "ses_1",
  seq,
  kind,
  data,
})

describe("deriveSessionView", () => {
  test("groups consecutive tool calls, matches tool_result by call_id, and records artifacts", () => {
    const view = deriveSessionView([
      ev(1, "input.promoted", { prompt: "Fix the bug in src/app.ts" }),
      ev(2, "run.started"),
      ev(3, "tool.started", { call_id: "c1", tool: "read_file", resource: "src/app.ts" }),
      ev(4, "tool.completed", { call_id: "c1", output: "const x = 1" }),
      ev(5, "tool.started", { call_id: "c2", tool: "edit_file", resource: "src/app.ts" }),
      ev(6, "message.committed", {
        role: "tool",
        content: [{ type: "tool_result", tool_use_id: "c2", content: "updated src/app.ts", is_error: false }],
      }),
      ev(7, "message.committed", {
        role: "assistant",
        content: [
          { type: "thinking", thinking: "Checked x and updated it." },
          { type: "text", text: "Fixed `src/app.ts`." },
        ],
      }),
      ev(8, "run.finished", { reason: "completed" }),
    ])

    expect(view.status).toBe("idle")
    expect(view.running).toBe(false)
    expect(view.timeline.map((item) => item.kind)).toEqual(["user", "toolGroup", "thinking", "assistant"])
    const group = view.timeline[1]
    expect(group.kind).toBe("toolGroup")
    if (group.kind === "toolGroup") {
      expect(group.calls).toHaveLength(2)
      expect(group.calls[0].output).toBe("const x = 1")
      expect(group.calls[1].output).toBe("updated src/app.ts")
      expect(group.calls[1].kind).toBe("edit")
    }
    expect(view.artifacts).toEqual([{ path: "src/app.ts", action: "edited", lastSeq: 5 }])
  })

  test("tracks unresolved approvals and questions and clears them when resolved", () => {
    const pending = deriveSessionView([
      ev(1, "run.started"),
      ev(2, "approval.requested", {
        request_id: "req_1",
        input_hash: "h1",
        policy_revision: "p1",
        tool: "bash",
        resource: "rm -rf dist",
        input: { command: "rm -rf dist" },
      }),
      ev(3, "question.requested", {
        question_id: "q_1",
        input_hash: "h2",
        input: { questions: [{ question: "Deploy now?", options: [{ label: "Yes" }, { label: "No" }] }] },
      }),
    ])
    expect(pending.status).toBe("approval")
    expect(pending.pendingApprovals).toHaveLength(1)
    expect(pending.pendingQuestions).toHaveLength(1)

    const afterApproval = deriveSessionView([
      ev(1, "run.started"),
      ev(2, "approval.requested", {
        request_id: "req_1",
        input_hash: "h1",
        policy_revision: "p1",
        tool: "bash",
        resource: "rm -rf dist",
      }),
      ev(3, "question.requested", {
        question_id: "q_1",
        input_hash: "h2",
        input: { questions: [{ question: "Deploy now?", options: [{ label: "Yes" }] }] },
      }),
      ev(4, "approval.resolved", { request_id: "req_1", decision: "allow" }),
    ])
    expect(afterApproval.status).toBe("question")
    expect(afterApproval.pendingApprovals).toHaveLength(0)
    expect(afterApproval.pendingQuestions).toHaveLength(1)
  })

  test("extracts latest context window, cache hit ratio, and usage revision from usage events", () => {
    const view = deriveSessionView([
      ev(1, "run.started"),
      ev(2, "usage", {
        context_tokens: 12694,
        context_window: 983040,
        cache: { hitRatio: 0.42 },
        context_parts: {
          parts: [
            { kind: "system", tokens: 4982 },
            { kind: "tools", tokens: 7711 },
            { kind: "user", tokens: 1 },
          ],
        },
        model: "deepseek-v4-1-flash-261017",
      }),
      ev(3, "run.finished", { reason: "completed" }),
    ])
    expect(view.running).toBe(false)
    expect(view.usageRevision).toBe(3)
    expect(view.latestContext).toEqual({
      tokens: 12694,
      window: 983040,
      cacheHitRatio: 0.42,
      parts: [
        { kind: "system", tokens: 4982 },
        { kind: "tools", tokens: 7711 },
        { kind: "user", tokens: 1 },
      ],
      model: "deepseek-v4-1-flash-261017",
      route: undefined,
    })
  })

  test("hides reverted turns after revert.committed and restores them on session.unreverted", () => {
    const base = [
      ev(1, "input.promoted", { prompt: "turn 1" }),
      ev(2, "message.committed", { role: "assistant", content: [{ type: "text", text: "answer 1" }] }),
      ev(3, "input.promoted", { prompt: "turn 2" }),
      ev(4, "message.committed", { role: "assistant", content: [{ type: "text", text: "answer 2" }] }),
      ev(5, "revert.committed", { boundary_seq: 3, scope: "both", reverted: 2 }),
    ]
    const reverted = deriveSessionView(base)
    expect(reverted.timeline.map((item) => item.kind)).toEqual(["user", "assistant"])
    expect(reverted.timeline[0].kind === "user" ? reverted.timeline[0].text : "").toBe("turn 1")

    const restored = deriveSessionView([...base, ev(6, "session.unreverted", { restored: 2 })])
    expect(restored.timeline.map((item) => item.kind)).toEqual(["user", "assistant", "user", "assistant"])
  })

  test("replaces generic failed reason with detailed stop_failure message", () => {
    const view = deriveSessionView([
      ev(1, "input.promoted", { prompt: "你好" }),
      ev(2, "run.started"),
      ev(3, "run.finished", { reason: "failed" }),
      ev(4, "stop_failure", { message: "provider returned 402: insufficient wallet balance" }),
    ])
    expect(view.running).toBe(false)
    expect(view.timeline).toHaveLength(2)
    const failure = view.timeline[1]
    expect(failure.kind).toBe("failure")
    if (failure.kind === "failure") {
      expect(failure.reason).toBe("provider returned 402: insufficient wallet balance")
    }
  })

  test("clears retryNotice once provider recovers and starts tools", () => {
    const duringRetry = deriveSessionView([
      ev(1, "run.started"),
      ev(2, "provider.retry", { attempt: 1, reason: "upstream 502" }),
    ])
    expect(duringRetry.retryNotice).toEqual({ attempt: 1, reason: "upstream 502" })

    const afterToolStart = deriveSessionView([
      ev(1, "run.started"),
      ev(2, "provider.retry", { attempt: 1, reason: "upstream 502" }),
      ev(3, "tool.started", { call_id: "c1", tool: "read", input: { file_path: "README.md" } }),
    ])
    expect(afterToolStart.retryNotice).toBeUndefined()
  })

  test("keeps committed tool_use running in activeTools until user/tool result settles it", () => {
    const runningView = deriveSessionView([
      ev(1, "run.started"),
      ev(2, "message.committed", {
        role: "assistant",
        content: [{ type: "tool_use", id: "call_render", name: "render_image", input: { path: "card.png" } }],
      }),
    ])
    expect(runningView.activeTools).toHaveLength(1)
    expect(runningView.activeTools[0]?.tool).toBe("render_image")
    expect(runningView.activeTools[0]?.status).toBe("running")

    const settledView = deriveSessionView([
      ev(1, "run.started"),
      ev(2, "message.committed", {
        role: "assistant",
        content: [{ type: "tool_use", id: "call_render", name: "render_image", input: { path: "card.png" } }],
      }),
      ev(3, "message.committed", {
        role: "user",
        content: [{ type: "tool_result", tool_use_id: "call_render", content: "ok" }],
      }),
    ])
    expect(settledView.activeTools).toHaveLength(0)
  })
})

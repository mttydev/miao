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
})

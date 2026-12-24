import { describe, expect, test } from "bun:test"
import { buildGoalResumePrompt, deriveSessionGoalState } from "./goal-resume"

describe("goal-resume", () => {
  test("detects interrupted runs with open steps and generates a structured resume prompt", () => {
    const state = deriveSessionGoalState({
      sessionState: {
        goal: { value: { objective: "完成作业第 3 章代码并跑通单测", status: "active" } },
      },
      events: [
        { session_id: "s1", seq: 1, kind: "input.promoted", data: { prompt: "开始做第 3 章" } },
        { session_id: "s1", seq: 2, kind: "run.started", data: {} },
        { session_id: "s1", seq: 3, kind: "run.finished", data: { reason: "interrupted" } },
        { session_id: "s1", seq: 4, kind: "stop_failure", data: { message: "network disconnected" } },
      ],
      todos: [
        { id: "1", content: "实现核心算法", status: "completed" },
        { id: "2", content: "补齐边界单元测试", status: "in_progress" },
      ],
      recoveries: [],
      isRunning: false,
    })

    expect(state.objective).toBe("完成作业第 3 章代码并跑通单测")
    expect(state.completedCount).toBe(1)
    expect(state.openCount).toBe(1)
    expect(state.progressPct).toBe(50)
    expect(state.interrupted).toBe(true)
    expect(state.interruptedReason).toBe("network disconnected")
    expect(state.needsResume).toBe(true)

    const prompt = buildGoalResumePrompt(state, true)
    expect(prompt).toContain("完成作业第 3 章代码并跑通单测")
    expect(prompt).toContain("补齐边界单元测试")
    expect(prompt).toContain("network disconnected")
  })

  test("marks needsResume when unresolved tool recoveries exist even without todos", () => {
    const state = deriveSessionGoalState({
      events: [],
      todos: [],
      recoveries: [
        {
          call_id: "call_1",
          run_id: "run_1",
          tool: "bash",
          origin: "model",
          outcome: "unknown",
          resolution: null,
        },
      ],
      isRunning: false,
    })
    expect(state.needsResume).toBe(true)
    expect(state.unresolvedRecoveries).toHaveLength(1)
  })

  test("does not trigger needsResume when run completed cleanly", () => {
    const state = deriveSessionGoalState({
      events: [
        { session_id: "s1", seq: 1, kind: "run.started", data: {} },
        { session_id: "s1", seq: 2, kind: "run.finished", data: { reason: "completed" } },
      ],
      todos: [{ id: "1", content: "done", status: "completed" }],
      recoveries: [],
      isRunning: false,
    })
    expect(state.interrupted).toBe(false)
    expect(state.needsResume).toBe(false)
  })
})

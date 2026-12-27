import { describe, expect, test } from "bun:test"
import type { EngineEvent, EngineProgress } from "@miao/client/engine"
import {
  createEngineReader,
  progressDeltaText,
  progressReasoningDeltaText,
  type EngineTransport,
} from "./engine-reader"

// Captured from `session_catalog` on `miao serve` built from this tree.
const catalog = [
  {
    session_id: "ses_b",
    title: "Catalog probe",
    updated_at_ms: 1794232836295,
    archived_at_ms: null,
    parent_session_id: null,
    pinned_at_ms: null,
    preview: null,
  },
  { session_id: "ses_a", title: "Older", updated_at_ms: 1794232800000, archived_at_ms: null },
  { session_id: "ses_c", title: "Archived", updated_at_ms: 1794232900000, archived_at_ms: 1794232900001 },
]

const snapshot = {
  session_id: "ses_b",
  title: "Catalog probe",
  cursor: 7,
  message_count: 3,
  has_messages: true,
  pending: [{}, {}],
  approvals: [{}],
}

// The transport's own HTTP behaviour is covered in `packages/client`, where a
// real server runs outside happy-dom; here the reader's composition is the subject.
function transport(result: Record<string, unknown>) {
  const calls: Array<{ method: string; params?: unknown }> = []
  const subscribed: string[] = []
  const unsubscribed: string[] = []
  let onEvent: ((event: EngineEvent) => void) | undefined
  let onProgress: ((event: EngineProgress) => void) | undefined
  const fake: EngineTransport = {
    request: async (method, params) => {
      calls.push({ method, params })
      if (method in result) return result[method]
      throw new Error(`unexpected ${method}`)
    },
    subscribe: async (session) => {
      subscribed.push(session)
    },
    unsubscribe: (session) => {
      unsubscribed.push(session)
    },
    onEvent: (handler) => {
      onEvent = handler
    },
    onProgress: (handler) => {
      onProgress = handler
    },
    close: async () => {},
  }
  return {
    fake,
    calls,
    subscribed,
    unsubscribed,
    emit: (event: EngineEvent) => onEvent?.(event),
    emitProgress: (event: EngineProgress) => onProgress?.(event),
  }
}

describe("engine reader", () => {
  test("reads the catalog, newest first, hiding archived Sessions", async () => {
    const { fake, calls } = transport({ session_catalog: catalog })
    const reader = createEngineReader({ url: "http://127.0.0.1:4096", token: "t", transport: fake })
    try {
      expect((await reader.sessions()).map((session) => session.title)).toEqual(["Catalog probe", "Older"])
      expect((await reader.sessions({ includeArchived: true })).map((session) => session.title)).toEqual([
        "Archived",
        "Catalog probe",
        "Older",
      ])
      expect(calls[0]).toEqual({ method: "session_catalog" })
    } finally {
      await reader.close()
    }
  })

  test("reads one Session's header", async () => {
    const { fake, calls } = transport({ snapshot })
    const reader = createEngineReader({ url: "http://127.0.0.1:4096", token: "t", transport: fake })
    try {
      expect(await reader.snapshot("ses_b")).toMatchObject({
        id: "ses_b",
        cursor: 7,
        messageCount: 3,
        hasMessages: true,
        pending: 2,
        approvals: 1,
      })
      expect(calls[0]).toEqual({ method: "snapshot", params: { session_id: "ses_b" } })
    } finally {
      await reader.close()
    }
  })

  test("sends pin, archive and remove as their engine methods", async () => {
    const { fake, calls } = transport({ pin: { accepted: true, pinned: true }, archive: { accepted: true, archived: true }, remove: { accepted: true } })
    const reader = createEngineReader({ url: "http://127.0.0.1:4096", token: "t", transport: fake })
    try {
      await reader.pin("ses_b", true)
      await reader.archive("ses_b", true)
      await reader.remove("ses_b")
      expect(calls).toEqual([
        { method: "pin", params: { session_id: "ses_b", pinned: true } },
        { method: "archive", params: { session_id: "ses_b", archived: true } },
        { method: "remove", params: { session_id: "ses_b" } },
      ])
    } finally {
      await reader.close()
    }
  })

  test("reads the model catalog and binds a selection", async () => {
    const rows = [{ account: "default", model: "m1", model_key: "p/m1", protocol: "openai-chat", route_id: null }]
    const { fake, calls } = transport({ model_catalog: rows, select_model: { binding: {}, changed: true } })
    const reader = createEngineReader({ url: "http://127.0.0.1:4096", token: "t", transport: fake })
    try {
      expect(await reader.modelCatalog()).toEqual(rows)
      await reader.selectModel("ses_b", { protocol: "openai-chat", model: "m1", route_id: "p/m1" })
      expect(calls[1]).toEqual({
        method: "select_model",
        params: { session_id: "ses_b", binding: { protocol: "openai-chat", model: "m1", route_id: "p/m1" } },
      })
    } finally {
      await reader.close()
    }
  })

  test("fans progress frames out to the Session's progress subscribers", async () => {
    const { fake, emitProgress } = transport({})
    const reader = createEngineReader({ url: "http://127.0.0.1:4096", token: "t", transport: fake })
    const deltas: string[] = []
    const other: string[] = []
    try {
      const off = reader.subscribeProgress("ses_b", (event) => deltas.push(progressDeltaText(event) ?? ""))
      reader.subscribeProgress("ses_a", (event) => other.push(progressDeltaText(event) ?? ""))
      emitProgress({ session_id: "ses_b", kind: "text.delta", text: "he" })
      emitProgress({
        session_id: "ses_b",
        kind: "provider.delta",
        data: { delta: { kind: "text.delta", text: "llo" } },
      })
      emitProgress({ session_id: "ses_a", kind: "text.delta", text: "x" })
      off()
      emitProgress({ session_id: "ses_b", kind: "text.delta", text: "!" })
      expect(deltas).toEqual(["he", "llo"])
      expect(other).toEqual(["x"])
      expect(
        progressDeltaText({
          session_id: "s",
          kind: "provider.delta",
          data: { delta: { kind: "text.delta", text: "7\n8\n9" } },
        }),
      ).toEqual("7\n8\n9")
      expect(progressDeltaText({ session_id: "s", kind: "run.started" })).toBeUndefined()
    } finally {
      await reader.close()
    }
  })

  test("opens one stream per Session, fans events out, and releases the stream when the last subscriber detaches", async () => {
    const { fake, subscribed, unsubscribed, emit } = transport({})
    const reader = createEngineReader({ url: "http://127.0.0.1:4096", token: "t", transport: fake })
    const first: number[] = []
    const second: number[] = []
    const other: number[] = []
    try {
      const offFirst = await reader.subscribe("ses_b", (event) => first.push(event.seq))
      const offSecond = await reader.subscribe("ses_b", (event) => second.push(event.seq))
      const offOther = await reader.subscribe("ses_a", (event) => other.push(event.seq))
      expect(subscribed).toEqual(["ses_b", "ses_a"])

      emit({ session_id: "ses_b", seq: 1, kind: "message.updated", data: {} })
      emit({ session_id: "ses_b", seq: 2, kind: "message.updated", data: {} })
      emit({ session_id: "ses_a", seq: 9, kind: "message.updated", data: {} })
      expect(first).toEqual([1, 2])
      expect(second).toEqual([1, 2])
      expect(other).toEqual([9])

      offFirst()
      expect(unsubscribed).toEqual([])
      emit({ session_id: "ses_b", seq: 3, kind: "message.updated", data: {} })
      expect(first).toEqual([1, 2])
      expect(second).toEqual([1, 2, 3])

      offSecond()
      expect(unsubscribed).toEqual(["ses_b"])

      // Re-subscribing after release opens a fresh stream.
      await reader.subscribe("ses_b", (event) => first.push(event.seq))
      expect(subscribed).toEqual(["ses_b", "ses_a", "ses_b"])
      offOther()
      expect(unsubscribed).toEqual(["ses_b", "ses_a"])
    } finally {
      await reader.close()
    }
  })
})

describe("engine reader events", () => {
  const page = (from: number, count: number, session = "ses_b") =>
    Array.from({ length: count }, (_, index) => ({
      session_id: session,
      seq: from + index,
      kind: "message.committed",
      data: {},
    }))

  test("asks once and returns a short page as the whole tail", async () => {
    const calls: Array<{ method: string; params?: unknown }> = []
    const events = page(4, 3)
    const reader = createEngineReader({
      url: "http://127.0.0.1:4096",
      token: "t",
      transport: {
        request: async (method, params) => {
          calls.push({ method, params })
          return events
        },
        subscribe: async () => {},
        onEvent: () => {},
        close: async () => {},
      },
    })
    expect((await reader.events("ses_b", 3)).map((event) => event.seq)).toEqual([4, 5, 6])
    expect(calls).toEqual([{ method: "events", params: { session_id: "ses_b", after: 3 } }])
    await reader.close()
  })

  test("continues from the last seq until a short page arrives", async () => {
    const calls: Array<{ method: string; params?: unknown }> = []
    const reader = createEngineReader({
      url: "http://127.0.0.1:4096",
      token: "t",
      transport: {
        request: async (method, params) => {
          calls.push({ method, params })
          const after = (params as { after: number }).after
          if (after === 0) return page(1, 100)
          return page(101, 3)
        },
        subscribe: async () => {},
        onEvent: () => {},
        close: async () => {},
      },
    })
    const events = await reader.events("ses_b")
    expect(events).toHaveLength(103)
    expect(events.at(-1)?.seq).toBe(103)
    expect(calls).toEqual([
      { method: "events", params: { session_id: "ses_b", after: 0 } },
      { method: "events", params: { session_id: "ses_b", after: 100 } },
    ])
    await reader.close()
  })

  test("rejects a page that belongs to another Session or repeats a cursor", async () => {
    const build = (result: unknown) =>
      createEngineReader({
        url: "http://127.0.0.1:4096",
        token: "t",
        transport: {
          request: async () => result,
          subscribe: async () => {},
          onEvent: () => {},
          close: async () => {},
        },
      })
    await expect(build(page(1, 1, "ses_other")).events("ses_b")).rejects.toThrow(/session_id|events/)
    await expect(build([{ session_id: "ses_b", seq: 5, kind: "x", data: {} }]).events("ses_b", 5)).rejects.toThrow(
      /events/,
    )
    await expect(build({ not: "an array" }).events("ses_b")).rejects.toThrow(/events/)
  })

  test("extracts reasoning deltas from both bare and provider-wrapped progress frames", () => {
    expect(progressReasoningDeltaText({ kind: "reasoning.delta", text: "step 1" })).toBe("step 1")
    expect(
      progressReasoningDeltaText({
        kind: "provider.delta",
        data: { delta: { kind: "reasoning.delta", text: "step 2" } },
      }),
    ).toBe("step 2")
    expect(progressReasoningDeltaText({ kind: "text.delta", text: "answer" })).toBeUndefined()
  })

  test("dispatches mode, auto_approve, state, vcs, usage, jobs, shell, fork, compact, and question rejection", async () => {
    const { fake, calls } = transport({
      mode: { accepted: true, mode: "plan" },
      auto_approve: { auto_approve: false },
      state: { todos: null, goal: null, plan: null },
      vcs_status: { repository: true, branch: "main", files: [] },
      vcs_diff: { path: "README.md", diff: "+hi", untracked: false },
      usage: { tokens: 10 },
      usage_hourly: { buckets: [], providers: [], models: [], totals: { turns: 2, tokens: 100, cost_micros: 5000 } },
      quota: { providers: [] },
      jobs: { jobs: [], subagents: [] },
      shell: { call_id: "c1", state: "pending" },
      shell_status: { state: "ended", result: { exit_code: 0, output: "ok" } },
      fork_session: { session_id: "ses_fork" },
      request_compact: { accepted: true },
      reject_question: { accepted: true },
      approve_persistent: { accepted: true },
    })
    const reader = createEngineReader({ url: "http://127.0.0.1:4096", token: "t", transport: fake })
    try {
      await reader.setMode("ses_b", "plan")
      await reader.setAutoApprove(false)
      await reader.state("ses_b")
      await reader.vcsStatus("ses_b")
      await reader.vcsDiff("ses_b", "README.md")
      await reader.usage("ses_b")
      await reader.usageHourly(24)
      await reader.quota()
      await reader.jobs("ses_b")
      await reader.shell("ses_b", "git status", 5000)
      await reader.shellStatus("ses_b", "c1")
      await reader.fork("ses_b", "ses_fork")
      await reader.compact("ses_b", "keep diff")
      await reader.rejectQuestion("ses_b", { question_id: "q1", input_hash: "h".repeat(64) })
      await reader.approvePersistent("ses_b", { request_id: "r1", decision: "allow" })
      expect(calls.map((call) => call.method)).toEqual([
        "mode",
        "auto_approve",
        "state",
        "vcs_status",
        "vcs_diff",
        "usage",
        "usage_hourly",
        "quota",
        "jobs",
        "shell",
        "shell_status",
        "fork_session",
        "request_compact",
        "reject_question",
        "approve_persistent",
      ])
    } finally {
      await reader.close()
    }
  })

  test("reconnects automatically after an unexpected stream drop from the latest seen cursor", async () => {
    const subscribed: Array<{ session: string; after: number }> = []
    let onEvent: ((event: EngineEvent) => void) | undefined
    let onStreamEnd: ((session: string, error: unknown) => void) | undefined
    const fake: EngineTransport = {
      request: async () => null,
      subscribe: async (session, after = 0) => {
        subscribed.push({ session, after })
      },
      unsubscribe: () => {},
      onEvent: (handler) => {
        onEvent = handler
      },
      onStreamEnd: (handler) => {
        onStreamEnd = handler
      },
      close: async () => {},
    }
    const reader = createEngineReader({ url: "http://127.0.0.1:4096", token: "t", transport: fake })
    const received: number[] = []
    try {
      const detach = await reader.subscribe("ses_b", (event) => received.push(event.seq), 2)
      onEvent?.({ session_id: "ses_b", seq: 5, kind: "input.admitted", data: {} })
      expect(received).toEqual([5])
      onStreamEnd?.("ses_b", new Error("stream dropped"))
      for (let i = 0; i < 40 && subscribed.length < 2; i++) await Bun.sleep(50)
      expect(subscribed).toEqual([
        { session: "ses_b", after: 2 },
        { session: "ses_b", after: 5 },
      ])
      detach()
    } finally {
      await reader.close()
    }
  })

  test("routes workspace and session cron RPCs cleanly", async () => {
    const calls: Array<{ method: string; params: unknown }> = []
    const fake: EngineTransport = {
      request: async (method, params) => {
        calls.push({ method, params })
        if (method === "all_crons" || method === "crons") return []
        if (method === "cancel_cron") return { accepted: true }
        return { cron_id: "c1", session_id: "ses_1", cron: "0 9 * * 1-5", state: "scheduled" }
      },
      subscribe: async () => {},
      onEvent: () => {},
      onProgress: () => {},
      close: async () => {},
    }
    const reader = createEngineReader({ url: "http://127.0.0.1:4096", token: "t", transport: fake })
    try {
      await reader.crons(undefined, "/repo")
      await reader.crons("ses_1")
      await reader.createCron("ses_1", { prompt: "check", cron: "0 9 * * 1-5" }, "Morning")
      await reader.cancelCron("ses_1", "c1")
      expect(calls).toEqual([
        { method: "all_crons", params: { location: "/repo" } },
        { method: "crons", params: { session_id: "ses_1" } },
        {
          method: "create_cron",
          params: {
            session_id: "ses_1",
            name: "Morning",
            input: { prompt: "check", cron: "0 9 * * 1-5", recurring: true, delivery: "queue" },
          },
        },
        { method: "cancel_cron", params: { session_id: "ses_1", cron_id: "c1" } },
      ])
    } finally {
      await reader.close()
    }
  })

  test("dispatches structured forge repo_info, pr_list, and pr_detail RPCs", async () => {
    const calls: Array<{ method: string; params: unknown }> = []
    const fake: EngineTransport = {
      request: async (method, params) => {
        calls.push({ method, params })
        if (method === "repo_info") return { repository: true, supported: true, provider: "github" }
        if (method === "pr_list") return { repo: { repository: true, supported: true, provider: "github" }, authenticated: true, pulls: [] }
        return { repo: { repository: true, supported: true, provider: "github" }, pr: null }
      },
      subscribe: async () => {},
      onEvent: () => {},
      onProgress: () => {},
      close: async () => {},
    }
    const reader = createEngineReader({ url: "http://127.0.0.1:4096", token: "t", transport: fake })
    try {
      await reader.repoInfo("ses_1")
      await reader.prList("ses_1", { state: "open", limit: 15 })
      await reader.prDetail("ses_1")
      await reader.prDetail("ses_1", 42)
      expect(calls).toEqual([
        { method: "repo_info", params: { session_id: "ses_1" } },
        { method: "pr_list", params: { session_id: "ses_1", state: "open", limit: 15 } },
        { method: "pr_detail", params: { session_id: "ses_1" } },
        { method: "pr_detail", params: { session_id: "ses_1", number: 42 } },
      ])
    } finally {
      await reader.close()
    }
  })

  test("dispatches operator interactive PTY terminal RPCs cleanly", async () => {
    const calls: Array<{ method: string; params: unknown }> = []
    const fake: EngineTransport = {
      request: async (method, params) => {
        calls.push({ method, params })
        if (method === "terminal_list") return { terminals: [{ id: "term_1" }] }
        if (method === "terminal_start") return { id: "term_1", rows: 24, cols: 100 }
        if (method === "terminal_read") return { id: "term_1", output: "ok\n", cursor: 3 }
        return { id: "term_1", accepted: true }
      },
      subscribe: async () => {},
      onEvent: () => {},
      onProgress: () => {},
      close: async () => {},
    }
    const reader = createEngineReader({ url: "http://127.0.0.1:4096", token: "t", transport: fake })
    try {
      await reader.terminalStart("ses_1", { rows: 24, cols: 100 })
      expect(await reader.terminalList("ses_1")).toEqual([{ id: "term_1" }])
      await reader.terminalWrite("ses_1", "term_1", "ls\n")
      await reader.terminalRead("ses_1", "term_1", 0)
      await reader.terminalResize("ses_1", "term_1", 30, 120)
      await reader.terminalStop("ses_1", "term_1")
      expect(calls).toEqual([
        { method: "terminal_start", params: { session_id: "ses_1", rows: 24, cols: 100 } },
        { method: "terminal_list", params: { session_id: "ses_1" } },
        { method: "terminal_write", params: { session_id: "ses_1", id: "term_1", input: "ls\n" } },
        { method: "terminal_read", params: { session_id: "ses_1", id: "term_1", cursor: 0 } },
        { method: "terminal_resize", params: { session_id: "ses_1", id: "term_1", rows: 30, cols: 120 } },
        { method: "terminal_stop", params: { session_id: "ses_1", id: "term_1" } },
      ])
    } finally {
      await reader.close()
    }
  })

  test("dispatches delivery_proof RPC cleanly", async () => {
    const calls: Array<{ method: string; params: unknown }> = []
    const fake: EngineTransport = {
      request: async (method, params) => {
        calls.push({ method, params })
        return { session_id: "ses_1", verified_status: "verified", proof_short_id: "abcdef1234567890" }
      },
      subscribe: async () => {},
      onEvent: () => {},
      onProgress: () => {},
      close: async () => {},
    }
    const reader = createEngineReader({ url: "http://127.0.0.1:4096", token: "t", transport: fake })
    try {
      const proof = await reader.deliveryProof("ses_1")
      expect(proof.verified_status).toBe("verified")
      expect(calls).toEqual([{ method: "delivery_proof", params: { session_id: "ses_1" } }])
    } finally {
      await reader.close()
    }
  })

  test("dispatches speculative branch race RPCs cleanly", async () => {
    const calls: Array<{ method: string; params: unknown }> = []
    const fake: EngineTransport = {
      request: async (method, params) => {
        calls.push({ method, params })
        if (method === "branch_race_status") return { candidates: [] }
        return { ok: true }
      },
      subscribe: async () => {},
      onEvent: () => {},
      onProgress: () => {},
      close: async () => {},
    }
    const reader = createEngineReader({ url: "http://127.0.0.1:4096", token: "t", transport: fake })
    try {
      await reader.branchRaceStart("ses_parent", {
        prompt: "fix login bug",
        verifyCommand: "bun test",
        candidates: [{ label: "Minimal" }, { label: "Refactor" }],
      })
      await reader.branchRaceStatus([{ session_id: "ses_a", worktree_path: "/tmp/a", label: "Minimal" }])
      await reader.branchRaceVerify("/tmp/a", "bun test", 30_000)
      await reader.branchRaceAdopt({
        parentSessionId: "ses_parent",
        winnerSessionId: "ses_a",
        winnerWorktreePath: "/tmp/a",
        cleanupWorktrees: ["race-1-0", "race-1-1"],
        cleanupSessions: ["ses_a", "ses_b"],
      })
      await reader.branchRaceDiscard({
        parentSessionId: "ses_parent",
        cleanupWorktrees: ["race-1-0"],
        cleanupSessions: ["ses_a"],
      })
      expect(calls).toEqual([
        {
          method: "branch_race_start",
          params: {
            session_id: "ses_parent",
            prompt: "fix login bug",
            verify_command: "bun test",
            candidates: [{ label: "Minimal" }, { label: "Refactor" }],
          },
        },
        {
          method: "branch_race_status",
          params: { candidates: [{ session_id: "ses_a", worktree_path: "/tmp/a", label: "Minimal" }] },
        },
        {
          method: "branch_race_verify",
          params: { worktree_path: "/tmp/a", command: "bun test", timeout_ms: 30_000 },
        },
        {
          method: "branch_race_adopt",
          params: {
            parent_session_id: "ses_parent",
            winner_session_id: "ses_a",
            winner_worktree_path: "/tmp/a",
            cleanup_worktrees: ["race-1-0", "race-1-1"],
            cleanup_sessions: ["ses_a", "ses_b"],
          },
        },
        {
          method: "branch_race_discard",
          params: {
            parent_session_id: "ses_parent",
            cleanup_worktrees: ["race-1-0"],
            cleanup_sessions: ["ses_a"],
          },
        },
      ])
    } finally {
      await reader.close()
    }
  })
})

import { describe, expect, test } from "bun:test"
import {
  buildSessionReferenceSnapshot,
  composePromptWithMentions,
  extractActiveMentionQuery,
  parseWorkspaceFileList,
  rankMentionCandidates,
  removeMentionTrigger,
} from "./mentions"

describe("extractActiveMentionQuery", () => {
  test("detects mention at start and after whitespace", () => {
    expect(extractActiveMentionQuery("@", 1)).toEqual({ start: 0, end: 1, query: "" })
    expect(extractActiveMentionQuery("fix @src/app", 12)).toEqual({ start: 4, end: 12, query: "src/app" })
    expect(extractActiveMentionQuery("line1\n@foo bar", 10)).toEqual({ start: 6, end: 10, query: "foo" })
  })

  test("ignores emails and completed tokens followed by space", () => {
    expect(extractActiveMentionQuery("mail user@example.com", 21)).toBeUndefined()
    expect(extractActiveMentionQuery("check @foo next", 15)).toBeUndefined()
  })
})

describe("parseWorkspaceFileList", () => {
  test("normalizes slashes, strips leading ./, deduplicates, and caps output", () => {
    const parsed = parseWorkspaceFileList("./src\\a.ts\nsrc/a.ts\n\n  README.md  \napps/b.tsx", 3)
    expect(parsed).toEqual(["src/a.ts", "README.md", "apps/b.tsx"])
  })
})

describe("rankMentionCandidates", () => {
  test("prioritizes virtual targets, changed files, and exact basename matches", () => {
    const items = rankMentionCandidates("", {
      changedFiles: ["apps/desktop/src/inspector.tsx"],
      artifactFiles: ["apps/desktop/src/events.ts"],
      workspaceFiles: ["README.md", "apps/desktop/src/inspector.tsx"],
    })
    expect(items[0]?.id).toBe("changes")
    expect(items[1]?.id).toBe("artifacts")
    expect(items[2]?.path).toBe("apps/desktop/src/inspector.tsx")
    expect(items[3]?.path).toBe("apps/desktop/src/events.ts")
  })

  test("matches fuzzy queries and excludes already selected mentions", () => {
    const items = rankMentionCandidates("insp", {
      changedFiles: [],
      artifactFiles: [],
      workspaceFiles: ["apps/desktop/src/inspector.tsx", "apps/desktop/src/index.tsx"],
      selectedIds: new Set(["file:apps/desktop/src/index.tsx"]),
    })
    expect(items.map((item) => item.path)).toEqual(["apps/desktop/src/inspector.tsx"])
  })
})

describe("removeMentionTrigger", () => {
  test("removes trigger token without leaving double spaces", () => {
    const res = removeMentionTrigger("review @insp please", { start: 7, end: 12, query: "insp" })
    expect(res).toEqual({ text: "review please", cursor: 7 })
  })
})

describe("composePromptWithMentions", () => {
  test("prepends structured context references for files and changes", () => {
    const out = composePromptWithMentions(
      "please review these",
      [
        { id: "file:src/a.ts", kind: "file", label: "a.ts", path: "src/a.ts" },
        { id: "changes", kind: "changes", label: "@changes" },
      ],
      { changedFiles: ["src/a.ts", "src/b.ts"] },
    )
    expect(out).toContain("Referenced context:")
    expect(out).toContain("- @src/a.ts")
    expect(out).toContain("- @changes (uncommitted git files: @src/a.ts, @src/b.ts)")
    expect(out.endsWith("\n\nplease review these")).toBe(true)
  })

  test("ranks past & externally synced sessions and injects bounded read-only session snapshots", () => {
    const ranked = rankMentionCandidates("支付", {
      changedFiles: [],
      artifactFiles: [],
      workspaceFiles: [],
      sessions: [
        { id: "ext_claude_123", title: "[Claude] 支付宝回调修复", detail: "外部同步", isExternal: true },
        { id: "ses_abc", title: "前端布局优化" },
      ],
    })
    expect(ranked).toHaveLength(1)
    expect(ranked[0]?.kind).toBe("session")
    expect(ranked[0]?.sessionId).toBe("ext_claude_123")

    const snap = buildSessionReferenceSnapshot(
      [
        { session_id: "ext_claude_123", seq: 1, kind: "input.promoted", data: { prompt: "修复支付宝签名校验" } },
        {
          session_id: "ext_claude_123",
          seq: 2,
          kind: "tool.started",
          data: { tool: "edit_file", resource: "bridge.py" },
        },
        {
          session_id: "ext_claude_123",
          seq: 3,
          kind: "message.committed",
          data: { role: "assistant", content: [{ type: "text", text: "已修复 RSA2 验签逻辑。" }] },
        },
      ],
      { sessionId: "ext_claude_123", title: "[Claude] 支付宝回调修复", maxChars: 600 },
    )
    expect(snap).toContain("Origin: Externally synced history")
    expect(snap).toContain("Touched files: bridge.py")
    expect(snap).toContain("已修复 RSA2 验签逻辑。")

    const composed = composePromptWithMentions(
      "延续这个方案加上退款",
      [{ id: "session:ext_claude_123", kind: "session", label: "[Claude] 支付宝回调修复", sessionId: "ext_claude_123" }],
      { sessionSnapshots: { ext_claude_123: snap } },
    )
    expect(composed).toContain('<referenced_session id="ext_claude_123"')
    expect(composed).toContain("已修复 RSA2 验签逻辑。")
    expect(composed.endsWith("延续这个方案加上退款")).toBe(true)
  })
})

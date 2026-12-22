import { describe, expect, test } from "bun:test"
import {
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
})

import { describe, expect, test } from "bun:test"
import {
  buildDiscardFileCommand,
  buildEditInMttyCommand,
  buildOpenInMttyCommand,
  filterFilesByScope,
  formatDiffReviewPrompt,
  parseUnifiedDiffLines,
} from "./diff-review"

describe("parseUnifiedDiffLines", () => {
  test("tracks old and new line numbers across hunks, additions, and deletions", () => {
    const sample = [
      "diff --git a/src/a.ts b/src/a.ts",
      "--- a/src/a.ts",
      "+++ b/src/a.ts",
      "@@ -10,3 +10,4 @@ export function demo() {",
      " const a = 1",
      "-const b = 2",
      "+const b = 3",
      "+const c = 4",
      " return a + b",
    ].join("\n")

    const parsed = parseUnifiedDiffLines(sample)
    expect(parsed[0]).toMatchObject({ kind: "header", commentable: false })
    expect(parsed[3]).toMatchObject({ kind: "hunk", commentable: false })
    expect(parsed[4]).toMatchObject({ kind: "context", oldLine: 10, newLine: 10, commentable: true })
    expect(parsed[5]).toMatchObject({ kind: "removed", oldLine: 11, commentable: true })
    expect(parsed[5].newLine).toBeUndefined()
    expect(parsed[6]).toMatchObject({ kind: "added", newLine: 11, commentable: true })
    expect(parsed[6].oldLine).toBeUndefined()
    expect(parsed[7]).toMatchObject({ kind: "added", newLine: 12, commentable: true })
    expect(parsed[7].oldLine).toBeUndefined()
    expect(parsed[8]).toMatchObject({ kind: "context", oldLine: 12, newLine: 13, commentable: true })
  })
})

describe("formatDiffReviewPrompt", () => {
  test("formats multi-line review comments with path:line anchors and snippets", () => {
    const prompt = formatDiffReviewPrompt([
      {
        id: "1",
        path: "src/app.ts",
        line: 42,
        side: "new",
        snippet: "+catch (err) {}",
        comment: "Do not swallow this error silently",
      },
      {
        id: "2",
        path: "src/util.ts",
        line: 15,
        side: "old",
        snippet: "-return null",
        comment: "Keep null guard for legacy callers",
      },
    ])
    expect(prompt).toContain("Please address these 2 code review comments:")
    expect(prompt).toContain("`src/app.ts:42`")
    expect(prompt).toContain("`catch (err) {}`")
    expect(prompt).toContain("Do not swallow this error silently")
    expect(prompt).toContain("`src/util.ts:15` (removed line)")
  })
})

describe("git discard and mtty ecosystem commands", () => {
  test("builds safe discard commands and rejects shell injection", () => {
    expect(buildDiscardFileCommand("src/foo.ts", false)).toBe('git checkout -- "src/foo.ts"')
    expect(buildDiscardFileCommand("src/new.ts", true)).toBe('git clean -f -- "src/new.ts"')
    expect(buildDiscardFileCommand("a.ts; $(whoami)", false)).toBeUndefined()
  })

  test("builds mtty pane and editor commands cleanly", () => {
    expect(buildOpenInMttyCommand("C:\\repo\\miao")).toBe('mtty-cli pane new --cwd "C:\\repo\\miao" || mtty')
    expect(buildOpenInMttyCommand()).toBe("mtty-cli pane new || mtty")
    expect(buildEditInMttyCommand("C:\\repo\\miao\\src\\app.ts")).toBe('mtty-cli edit "C:\\repo\\miao\\src\\app.ts"')
  })
})

describe("filterFilesByScope", () => {
  test("filters files to latest turn edits when scope is latest", () => {
    const files = [{ path: "src/a.ts" }, { path: "src/b.ts" }, { path: "README.md" }]
    expect(filterFilesByScope(files, "all", new Set(["src/a.ts"]))).toHaveLength(3)
    const filtered = filterFilesByScope(files, "latest", new Set(["C:/repo/src/b.ts"]))
    expect(filtered.map((f) => f.path)).toEqual(["src/b.ts"])
  })
})

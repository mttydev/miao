import { describe, expect, test } from "bun:test"
import { buildGitCommitCommand, extractPrUrl, normalizeWorktreeName } from "./git-workflow"

describe("git-workflow", () => {
  test("normalizes worktree names into safe single path components", () => {
    expect(normalizeWorktreeName("  Feat / Login Flow  ")).toBe("feat-login-flow")
    expect(normalizeWorktreeName("..weird--name..")).toBe("weird--name")
    expect(normalizeWorktreeName("   ")).toBe("")
  })

  test("builds safe cross-shell commit commands", () => {
    expect(buildGitCommitCommand("   ")).toBeUndefined()
    expect(buildGitCommitCommand('feat(ui): fix "quote" & `tick`\nline2')).toBe(
      `git add -A && git commit -m "feat(ui): fix \\"quote\\" & 'tick' line2"`,
    )
  })

  test("extracts GitHub PR and GitLab MR URLs from CLI output", () => {
    expect(extractPrUrl("Creating pull request...\nhttps://github.com/mttydev/miao/pull/3688\n")).toBe(
      "https://github.com/mttydev/miao/pull/3688",
    )
    expect(extractPrUrl("no url here")).toBeUndefined()
  })
})

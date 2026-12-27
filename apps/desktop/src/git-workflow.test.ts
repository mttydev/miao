import { describe, expect, test } from "bun:test"
import {
  buildFetchPrFeedbackCommand,
  buildGitCommitCommand,
  extractPrUrl,
  formatPrFeedbackPrompt,
  formatPrReviewGuidePrompt,
  normalizeWorktreeName,
  parsePrFeedback,
  prDetailToFeedback,
} from "./git-workflow"

describe("git-workflow", () => {
  test("normalizes worktree names into safe single path components", () => {
    expect(normalizeWorktreeName("Feat/Desktop UI!")).toBe("feat-desktop-ui")
    expect(normalizeWorktreeName("...fix_auth--")).toBe("fix_auth")
    expect(normalizeWorktreeName("   ")).toBe("")
  })

  test("builds safe cross-shell commit commands", () => {
    expect(buildGitCommitCommand("   ")).toBeUndefined()
    expect(buildGitCommitCommand('fix(desktop): quote "safe" $HOME `id`')).toBe(
      'git add -A && git commit -m "fix(desktop): quote \\"safe\\" HOME \'id\'"',
    )
  })

  test("extracts GitHub PR and GitLab MR URLs from CLI output", () => {
    expect(extractPrUrl("https://github.com/mttydev/miao/pull/3651\n")).toBe(
      "https://github.com/mttydev/miao/pull/3651",
    )
    expect(extractPrUrl("Created https://gitlab.com/org/repo/-/merge_requests/42")).toBe(
      "https://gitlab.com/org/repo/-/merge_requests/42",
    )
    expect(extractPrUrl("nothing here")).toBeUndefined()
  })

  test("parses PR checks and review comments and builds an actionable fix prompt", () => {
    expect(buildFetchPrFeedbackCommand()).toContain("gh pr view --json")
    const raw = JSON.stringify({
      number: 3805,
      title: "fix(desktop): tab wrap",
      url: "https://github.com/mttydev/miao/pull/3805",
      headRefName: "fix/desktop-inspector-tab-wrap",
      statusCheckRollup: [
        { name: "typecheck", conclusion: "SUCCESS", status: "COMPLETED" },
        {
          name: "unit tests (linux)",
          conclusion: "FAILURE",
          status: "COMPLETED",
          detailsUrl: "https://github.com/mttydev/miao/actions/runs/1/job/2",
        },
        { name: "e2e", conclusion: "", status: "IN_PROGRESS" },
      ],
      reviews: [
        { author: { login: "reviewer1" }, state: "CHANGES_REQUESTED", body: "Please add a unit test." },
        { author: { login: "coderabbitai[bot]" }, state: "COMMENTED", body: "Bot summary" },
      ],
      comments: [{ author: { login: "maintainer" }, body: "Also check English labels." }],
    })

    const feedback = parsePrFeedback(raw)
    expect(feedback).toBeDefined()
    expect(feedback!.failedChecks).toHaveLength(1)
    expect(feedback!.failedChecks[0].name).toBe("unit tests (linux)")
    expect(feedback!.pendingChecks).toBe(1)
    expect(feedback!.reviewNotes).toHaveLength(2)

    const prompt = formatPrFeedbackPrompt(feedback!, true)
    expect(prompt).toContain("PR #3805")
    expect(prompt).toContain("unit tests (linux)")
    expect(prompt).toContain("Please add a unit test.")
    expect(prompt).toContain("Also check English labels.")
  })

  test("returns undefined prompt when PR has no failures or review comments", () => {
    const feedback = parsePrFeedback(
      JSON.stringify({
        number: 12,
        title: "clean",
        statusCheckRollup: [{ name: "ci", conclusion: "SUCCESS", status: "COMPLETED" }],
        reviews: [],
        comments: [],
      }),
    )
    expect(feedback).toBeDefined()
    expect(formatPrFeedbackPrompt(feedback!, false)).toBeUndefined()
  })

  test("maps structured engine PrDetail directly into PrFeedback", () => {
    const feedback = prDetailToFeedback({
      number: 42,
      title: "feat: rust forge",
      url: "https://github.com/mttydev/miao/pull/42",
      branch: "feat/rust-forge",
      pending_checks: 1,
      failed_checks: [{ name: "ci-gate", status: "completed", conclusion: "failure", url: "https://example.com/1" }],
      review_notes: [{ author: "bob", state: "CHANGES_REQUESTED", body: "Add caching" }],
    })
    expect(feedback.number).toBe(42)
    expect(feedback.failedChecks).toHaveLength(1)
    expect(feedback.pendingChecks).toBe(1)
    expect(formatPrFeedbackPrompt(feedback, false)).toContain("Add caching")
    expect(formatPrFeedbackPrompt(feedback, false)).toContain("<external_pr_data>")
  })

  test("formats structured PR Review Guide inside prompt-injection-safe tags", () => {
    const prompt = formatPrReviewGuidePrompt(
      {
        number: 77,
        title: "feat: rust pr writes",
        url: "https://github.com/mttydev/miao/pull/77",
        branch: "feat/pr-writes",
        base_branch: "main",
        summary: "2 file(s), +120/-10 lines; 1 high-priority file(s) ordered first.",
        risk_flags: ["touches_security_or_ci"],
        steps: [
          {
            order: 1,
            path: "crates/miao-engine/src/forge.rs",
            category: "security_auth",
            risk: "high",
            additions: 100,
            deletions: 8,
            hint: "Audit token redaction",
            patch_excerpt: "+redact_secret(err, token)",
          },
        ],
      },
      true,
    )
    expect(prompt).toContain("<external_pr_data>")
    expect(prompt).toContain("</external_pr_data>")
    expect(prompt).toContain("PR #77")
    expect(prompt).toContain("[HIGH / security_auth] crates/miao-engine/src/forge.rs")
    expect(prompt).toContain("+redact_secret(err, token)")
  })
})

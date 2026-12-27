import { describe, expect, test } from "bun:test"
import {
  buildGenerateWorkspaceDocPrompt,
  workspaceDocRelativePath,
  workspaceDocTemplate,
} from "./workspace-memory"

describe("workspace-memory", () => {
  test("maps doc kinds to exact relative paths", () => {
    expect(workspaceDocRelativePath("memory")).toBe(".miao/MEMORY.md")
    expect(workspaceDocRelativePath("agents")).toBe("AGENTS.md")
  })

  test("generates localized starter templates and AI scan prompts", () => {
    expect(workspaceDocTemplate("memory", true)).toContain(".miao/MEMORY.md")
    expect(workspaceDocTemplate("agents", false)).toContain("AGENTS.md")
    expect(buildGenerateWorkspaceDocPrompt("memory", true)).toContain(".miao/MEMORY.md")
    expect(buildGenerateWorkspaceDocPrompt("agents", false)).toContain("AGENTS.md")
  })
})

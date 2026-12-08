import { describe, expect, test } from "bun:test"
import {
  buildTerminalSelection,
  detectTerminalRuntime,
  parseAgyModelsOutput,
  parseTerminalStatusLine,
  resolveAgySwitchCommand,
} from "../src/terminal-selection"

describe("terminal-selection", () => {
  test("parses agy models output with spinner noise and groups effort variants", () => {
    const raw = [
      "\r⠋ Fetching available models...\r⠙ Fetching available models...\rgemini-4-neon-high             Gemini 4 Neon (High)",
      "gemini-4-neon-xhigh            Gemini 4 Neon (XHigh)",
      "gemini-4-neon-medium           Gemini 4 Neon (Medium)",
      "gemini-4-neon-low              Gemini 4 Neon (Low)",
      "gemini-4-carbon-medium         Gemini 4 Carbon (Medium)",
      "gemini-4-carbon-high           Gemini 4 Carbon (High)",
      "gemini-pro-orchestrator-neon   Orchestrator (Neon)",
      "claude-opus-5-5-low            Claude Opus 5.5 (Low)",
      "claude-opus-5-5-high           Claude Opus 5.5 (High)",
    ].join("\n")

    const catalog = parseAgyModelsOutput(raw)
    expect(catalog.map((m) => m.id)).toEqual([
      "gemini-4-neon",
      "gemini-4-carbon",
      "gemini-pro-orchestrator-neon",
      "claude-opus-5-5",
    ])
    expect(catalog[0]).toMatchObject({
      id: "gemini-4-neon",
      providerID: "Gemini",
      name: "Gemini 4 Neon",
      variants: [{ id: "low" }, { id: "medium" }, { id: "high" }, { id: "xhigh" }],
      defaultSlug: "gemini-4-neon-high",
    })
    expect(catalog[2]).toMatchObject({
      id: "gemini-pro-orchestrator-neon",
      providerID: "Orchestrator",
      name: "Orchestrator (Neon)",
      variants: [],
    })
    expect(catalog[3]).toMatchObject({
      id: "claude-opus-5-5",
      providerID: "Claude",
      name: "Claude Opus 5.5",
      variants: [{ id: "low" }, { id: "high" }],
    })
    expect(resolveAgySwitchCommand(catalog, "gemini-4-neon", "xhigh")).toEqual({
      slug: "gemini-4-neon-xhigh",
      command: "/model gemini-4-neon-xhigh",
    })
    expect(resolveAgySwitchCommand(catalog, "gemini-pro-orchestrator-neon")).toEqual({
      slug: "gemini-pro-orchestrator-neon",
      command: "/model gemini-pro-orchestrator-neon",
    })
  })

  test("detects agy runtime and active model/effort/mode from live terminal status line", () => {
    const screen = [
      "● Ran 2 commands",
      "──────────────────────────────────────────────────────────────────────────",
      ">",
      "──────────────────────────────────────────────────────────────────────────",
      "esc to cancel                                         Gemini 4 Neon · high",
    ].join("\n")

    const runtime = detectTerminalRuntime({ title: "shell 1", plainScreen: screen })
    expect(runtime).toEqual({ id: "agy", name: "Antigravity (agy)" })

    const status = parseTerminalStatusLine(screen)
    expect(status).toEqual({ modelName: "Gemini 4 Neon", variant: "high" })

    const selection = buildTerminalSelection({ runtime, status })
    expect(selection.runtime.id).toBe("agy")
    expect(selection.runtime.modeLabel).toBe("执行模式")
    expect(selection.agents.map((a) => a.id)).toEqual(["auto", "accept-edits", "plan", "default"])
    expect(selection.current).toEqual({
      modelID: "gemini-4-neon",
      modelName: "Gemini 4 Neon",
      providerID: "Gemini",
      variant: "high",
    })
  })

  test("parses mode prefix alongside model and effort on status line", () => {
    const screen = "? for shortcuts                      accept-edits · Claude Opus 5.5 · medium"
    expect(parseTerminalStatusLine(screen)).toEqual({
      mode: "accept-edits",
      modelName: "Claude Opus 5.5",
      variant: "medium",
    })
  })

  test("identifies plain terminal shell when no AI CLI is active", () => {
    const screen = "dingzg@xx03:~/workspace/github$ "
    const runtime = detectTerminalRuntime({ title: "shell 1", plainScreen: screen })
    expect(runtime).toEqual({ id: "terminal", name: "终端 Shell" })
    const selection = buildTerminalSelection({ runtime, status: parseTerminalStatusLine(screen) })
    expect(selection.models).toEqual([])
    expect(selection.agents).toEqual([])
  })
})

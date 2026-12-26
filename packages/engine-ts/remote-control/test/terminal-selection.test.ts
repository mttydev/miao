import { describe, expect, test } from "bun:test"
import {
  buildTerminalSelection,
  canPaneBindAgyTranscript,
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
    expect(selection.agents.map((a) => a.id)).toEqual(["skip-permissions", "auto", "accept-edits", "plan", "default"])
    expect(selection.current).toEqual({
      agent: "default",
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

  test("returns terminal when at a bare shell prompt even in a miao directory or after exiting an AI CLI", () => {
    const screen = ["Antigravity session ended.", "(base) dingzg@xx03:~/workspace/github/miao$ "].join("\n")
    expect(
      detectTerminalRuntime({
        title: "dingzg@xx03: ~/workspace/github/miao",
        plainScreen: screen,
        hasAgyTranscript: true,
        activeAgent: "miao",
      }),
    ).toEqual({ id: "terminal", name: "终端 Shell" })
  })

  test("detects codex, claude, and miao runtimes inside mtty terminal panes", () => {
    expect(
      detectTerminalRuntime({
        title: "shell 2",
        plainScreen: "dingzg@xx03:~/repo$ codex\nOpenAI Codex v0.1\ngpt-5.4-codex · medium",
      }),
    ).toEqual({ id: "codex", name: "Codex" })

    expect(
      detectTerminalRuntime({
        title: "shell 2",
        plainScreen: "Claude Code v1.0\nbypass permissions on",
      }),
    ).toEqual({ id: "claude", name: "Claude Code" })

    const miaoRuntime = detectTerminalRuntime({
      title: "shell 2",
      plainScreen: "Ready   ! auto-approve   ctrl+x b 隐藏侧栏",
      activeAgent: "miao",
    })
    expect(miaoRuntime).toEqual({ id: "miao", name: "miao" })
    const miaoSelection = buildTerminalSelection({ runtime: miaoRuntime, status: {} })
    expect(miaoSelection.runtime).toEqual({ id: "miao", name: "miao", kind: "terminal" })
  })

  test("reports skip-permissions mode cleanly when active on agy", () => {
    const runtime = detectTerminalRuntime({
      title: "dingzg@xx03: ~/workspace/github",
      plainScreen: "? for shortcuts   Gemini 4 Neon · high",
    })
    const selection = buildTerminalSelection({
      runtime,
      status: { mode: "skip-permissions", modelName: "Gemini 4 Neon", variant: "high" },
    })
    expect(selection.current?.agent).toBe("skip-permissions")
    expect(selection.agents[0]?.id).toBe("skip-permissions")
  })

  test("preserves agy runtime when screen is empty or in alt screen with matched transcript", () => {
    const onEmpty = detectTerminalRuntime({
      title: "[终端] shell 5",
      plainScreen: "",
      hasAgyTranscript: true,
    })
    expect(onEmpty.id).toBe("agy")

    const onAltWithShellTail = detectTerminalRuntime({
      title: "[终端] shell 5",
      plainScreen: "PS C:\\Users\\demo> ",
      hasAgyTranscript: true,
      isAltScreen: true,
    })
    expect(onAltWithShellTail.id).toBe("agy")

    const backAtRealShell = detectTerminalRuntime({
      title: "[终端] shell 5",
      plainScreen: "Goodbye!\nuser@host:~$ ",
      hasAgyTranscript: true,
      isAltScreen: false,
    })
    expect(backAtRealShell.id).toBe("terminal")
  })

  test("detects Antigravity CLI 1.6+ banner with Gemini Neon and Helium modal as agy, not gemini", () => {
    const screen = [
      "(base) dingzg@host:~$ agy",
      "Antigravity CLI 1.6.1",
      "user@gmail.com (Google AI)",
      "Gemini Neon (High)",
      "~",
      "Introducing Gemini Helium",
      "The next evolution of Gemini models for efficient,",
      "esc to dismiss",
    ].join("\n")
    expect(detectTerminalRuntime({ title: "shell 4", plainScreen: screen })).toEqual({
      id: "agy",
      name: "Antigravity (agy)",
    })
  })

  test("strips Antigravity 1.6+ status badges and defaults agy mode to 'default' instead of undefined", () => {
    const status = parseTerminalStatusLine(
      "esc to cancel            Gemini Neon · high · ⚑ 1 needs you · alt+[ agents",
    )
    expect(status).toEqual({ modelName: "Gemini Neon", variant: "high" })

    const selection = buildTerminalSelection({
      runtime: { id: "agy", name: "Antigravity (agy)" },
      status,
    })
    expect(selection.current?.agent).toBe("default")
    expect(selection.current?.modelName).toBe("Gemini Neon")
    expect(selection.current?.variant).toBe("high")
  })

  test("detects Rust miao TUI footer and version banner as miao runtime", () => {
    const screen = [
      "miao v0.5.42",
      'Ask anything... "Fix a TODO in the codebase"',
      "Build  DeepSeek-V4.1-Flash · miao-hub",
      "ctrl+t variants  tab agents  ctrl+p commands",
      "~/workspace/github/miao",
    ].join("\n")
    expect(detectTerminalRuntime({ title: "shell 4", plainScreen: screen })).toEqual({
      id: "miao",
      name: "miao",
    })
  })

  test("does not hijack an active agy session to codex or claude when reply prose mentions them", () => {
    const screenWithCodexReply = [
      "解决办法：重新安装一遍全局 @openai/codex 覆盖损坏文件即可：",
      "npm install -g @openai/codex@latest",
      "codex --version",
      "要不要我现在直接在这台电脑上帮你重装并验证 codex --version？",
      ">",
    ].join("\n")

    expect(
      detectTerminalRuntime({
        title: "[终端] Mtty...",
        plainScreen: screenWithCodexReply,
        hasAgyTranscript: true,
        activeAgent: "agy",
      }),
    ).toEqual({ id: "agy", name: "Antigravity (agy)" })

    expect(
      detectTerminalRuntime({
        title: "[终端] Mtty...",
        plainScreen: "这里说一下 claude 和 codex 的区别\n>",
        hasAgyTranscript: true,
      }),
    ).toEqual({ id: "agy", name: "Antigravity (agy)" })

    expect(
      detectTerminalRuntime({
        title: "[终端] Mtty...",
        plainScreen: "你是什么模型 我现在在哪\n思考中...",
        activeAgent: "agy",
      }),
    ).toEqual({ id: "agy", name: "Antigravity (agy)" })
  })

  test("canPaneBindAgyTranscript rejects bare shells, plain commands, and non-agy AI CLIs", () => {
    // Bare cmd.exe / PowerShell with overlapping error & npm command text from another agy tab
    const cmdScreen = [
      "D:\\>codex",
      "Error: spawn EFTYPE",
      "PS D:\\> npm install -g @openai/codex@latest",
      "changed 2 packages in 22s",
      "PS D:\\> exit",
      "D:\\>",
    ].join("\n")
    expect(
      canPaneBindAgyTranscript({
        title: "C:\\Windows\\system32\\cmd.exe",
        plainScreen: cmdScreen,
      }),
    ).toBe(false)

    // Plain shell mid-command (no prompt line yet)
    expect(
      canPaneBindAgyTranscript({
        title: "C:\\Windows\\system32\\cmd.exe",
        plainScreen: "npm install -g @openai/codex@latest\nchanged 2 packages in 22s\nnpm notice New major version",
      }),
    ).toBe(false)

    // Active Codex, Claude Code, and miao TUI panes must never bind agy transcripts
    expect(
      canPaneBindAgyTranscript({
        title: "shell 2",
        plainScreen: "OpenAI Codex v0.180.0\ngpt-5.4-codex · medium\n? for shortcuts · 85% context left",
      }),
    ).toBe(false)
    expect(
      canPaneBindAgyTranscript({
        title: "shell 3",
        plainScreen: "Claude Code v1.0\nbypass permissions on\n? for shortcuts",
      }),
    ).toBe(false)
    expect(
      canPaneBindAgyTranscript({
        title: "shell 4",
        plainScreen: "miao v0.5.48\nctrl+x b 隐藏侧栏\n24H · 工作区",
      }),
    ).toBe(false)
    expect(
      canPaneBindAgyTranscript({
        title: "shell 5",
        plainScreen: "Working on task...",
        activeAgent: "codex",
      }),
    ).toBe(false)

    // Real agy panes (even with Windows cmd.exe title) are allowed
    expect(
      canPaneBindAgyTranscript({
        title: "C:\\Windows\\system32\\cmd.exe",
        plainScreen: "● Ran 2 commands\n>\nesc to cancel   Gemini 4 Neon · high",
      }),
    ).toBe(true)
    expect(
      canPaneBindAgyTranscript({
        title: "shell 1",
        plainScreen: "思考中...",
        activeAgent: "agy",
      }),
    ).toBe(true)
  })
})

import type { EngineAcpListResponse } from "@miao/app"
import { describe, expect, test } from "bun:test"
import {
  buildSelectableAcpAgents,
  createAcpExternalSession,
  guardrailToAcpCeiling,
} from "./acp-sessions"

describe("acp-sessions", () => {
  test("maps MiaoDesktop guardrail tiers monotonically to ACP permission ceilings", () => {
    expect(guardrailToAcpCeiling("plan")).toBe("read_only")
    expect(guardrailToAcpCeiling("ask")).toBe("prompted")
    expect(guardrailToAcpCeiling("assist")).toBe("prompted")
    expect(guardrailToAcpCeiling("full")).toBe("auto_approve")
  })

  test("merges configured agents with PATH-available official catalog entries and sorts ready agents first", () => {
    const list: EngineAcpListResponse = {
      tools_root: "/tmp/tools",
      agents: [
        {
          name: "custom-bot",
          command: ["custom-acp"],
          trust: "custom",
          auto_approve: false,
          installed: false,
          available_on_path: false,
        },
      ],
      catalog: [
        {
          id: "gemini",
          name: "Gemini CLI (ACP)",
          description: "Google Gemini CLI in ACP mode",
          homepage: "https://github.com/google-gemini/gemini-cli",
          trust: "official",
          command: ["gemini", "--experimental-acp"],
          install_hint: "npm install -g @google/gemini-cli",
          available_on_path: true,
        },
        {
          id: "agy",
          name: "Antigravity (ACP)",
          description: "Google Antigravity CLI over ACP",
          homepage: "https://antigravity.google/docs/install",
          trust: "official",
          command: ["agy", "acp"],
          install_hint: "https://antigravity.google/docs/install",
          available_on_path: true,
        },
        {
          id: "codex",
          name: "Codex (ACP)",
          description: "OpenAI Codex CLI via ACP",
          homepage: "https://github.com/agentclientprotocol/codex-acp",
          trust: "official",
          command: ["codex-acp"],
          install_hint: "npm install -g @agentclientprotocol/codex-acp",
          available_on_path: false,
        },
      ],
    }

    const agents = buildSelectableAcpAgents(list)
    expect(agents.map((a) => a.id)).toEqual(["agy", "gemini", "custom-bot", "codex"])
    expect(agents[0].available).toBe(true)
    expect(agents[1].available).toBe(true)
    expect(agents[2].configured).toBe(true)
    expect(agents[3].available).toBe(false)
  })

  test("creates external ACP sessions with explicit acp_ identity prefix", () => {
    const session = createAcpExternalSession(
      {
        id: "gemini",
        label: "Gemini CLI (ACP)",
        description: "Google Gemini CLI in ACP mode",
        command: ["gemini", "--experimental-acp"],
        trust: "official",
        available: true,
        configured: false,
      },
      "  Explain this repository architecture  ",
      "/workspace/demo",
    )
    expect(session.id.startsWith("acp_")).toBe(true)
    expect(session.agentId).toBe("gemini")
    expect(session.title).toBe("Explain this repository architecture")
    expect(session.workspace).toBe("/workspace/demo")
    expect(session.turns).toEqual([])
  })
})

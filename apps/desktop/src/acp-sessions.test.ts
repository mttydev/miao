import type { EngineAcpListResponse } from "@miao/app"
import { describe, expect, test } from "bun:test"
import {
  buildSelectableAcpAgents,
  createAcpExternalSession,
  extractAcpModelChoices,
  formatAcpQuotaBucketLabel,
  formatAcpQuotaReset,
  guardrailToAcpCeiling,
  resolveAcpModelLabel,
  resolveAcpThoughtLabel,
  summarizeAcpSessionUsage,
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

  test("extractAcpModelChoices prefers configOptions model + thought_level and falls back to models list", () => {
    const withConfig = extractAcpModelChoices({
      models: [
        { id: "gemini-4-neon-high", name: "Gemini Neon (High)" },
        { id: "claude-sonnet-5-5-medium", name: "Claude Sonnet 5.5 (Medium)" },
      ],
      currentModel: "gemini-4-neon-high",
      configOptions: [
        {
          id: "model",
          name: "Model",
          category: "model",
          current_value: "gemini-4-neon",
          options: [
            { value: "gemini-4-neon", name: "Gemini Neon" },
            { value: "claude-sonnet-5-5", name: "Claude Sonnet 5.5" },
          ],
        },
        {
          id: "thought_level",
          name: "Thinking Level",
          category: "thought_level",
          current_value: "high",
          options: [
            { value: "low", name: "Low" },
            { value: "high", name: "High" },
          ],
        },
      ],
      tier: "Google AI Ultra",
      probedAt: 1,
    })

    expect(withConfig.choices.map((c) => c.id)).toEqual(["gemini-4-neon", "claude-sonnet-5-5"])
    expect(withConfig.currentModel).toBe("gemini-4-neon")
    expect(withConfig.thoughtOption?.current_value).toBe("high")
    expect(withConfig.tier).toBe("Google AI Ultra")
    expect(resolveAcpModelLabel("claude-sonnet-5-5", withConfig.choices)).toBe("Claude Sonnet 5.5")
    expect(resolveAcpThoughtLabel("high", withConfig.thoughtOption)).toBe("High")

    const modelsOnly = extractAcpModelChoices({
      models: [{ id: "gpt-5.3-codex", name: "GPT-5.3 Codex" }],
      currentModel: "gpt-5.3-codex",
      configOptions: [],
      probedAt: 1,
    })
    expect(modelsOnly.choices).toEqual([{ id: "gpt-5.3-codex", name: "GPT-5.3 Codex", description: undefined }])
    expect(modelsOnly.currentModel).toBe("gpt-5.3-codex")
    expect(modelsOnly.thoughtOption).toBeUndefined()
  })

  test("summarizeAcpSessionUsage aggregates turns, tool calls, tokens, cache hit ratio, and per-model breakdown", () => {
    const summary = summarizeAcpSessionUsage({
      id: "acp_123",
      agentId: "agy",
      agentLabel: "Antigravity (ACP)",
      title: "Test",
      updatedAt: 1,
      model: "gemini-4-neon",
      contextUsage: { used: 15000, size: 1048576 },
      turns: [
        {
          id: "t1",
          prompt: "hello",
          text: "hi",
          state: "done",
          model: "gemini-4-neon",
          toolCalls: [{ id: "tc1", title: "read", status: "completed" }],
          violations: [],
          usage: {
            input_tokens: 10000,
            output_tokens: 200,
            cached_read_tokens: 2500,
            thought_tokens: 100,
            total_tokens: 10300,
          },
          createdAt: 1,
        },
        {
          id: "t2",
          prompt: "next",
          text: "ok",
          state: "done",
          model: "claude-sonnet-5-5",
          toolCalls: [
            { id: "tc2", title: "edit", status: "completed" },
            { id: "tc3", title: "test", status: "completed" },
          ],
          violations: [],
          usage: {
            input_tokens: 5000,
            output_tokens: 300,
            cached_read_tokens: 2500,
            thought_tokens: 50,
            total_tokens: 5350,
          },
          createdAt: 2,
        },
      ],
    })

    expect(summary.turns).toBe(2)
    expect(summary.toolCalls).toBe(3)
    expect(summary.inputTokens).toBe(15000)
    expect(summary.outputTokens).toBe(500)
    expect(summary.cachedReadTokens).toBe(5000)
    expect(summary.thoughtTokens).toBe(150)
    expect(summary.totalTokens).toBe(15650)
    expect(summary.cacheHitRatio).toBeCloseTo(1 / 3, 4)
    expect(summary.contextUsage).toEqual({ used: 15000, size: 1048576 })
    expect(summary.byModel).toEqual([
      { model: "gemini-4-neon", turns: 1, tokens: 10300 },
      { model: "claude-sonnet-5-5", turns: 1, tokens: 5350 },
    ])
  })

  test("formats ACP subscription quota bucket labels and reset countdowns accurately", () => {
    expect(
      formatAcpQuotaBucketLabel(
        { id: "gemini-5h", name: "Five Hour Limit Remaining", window: "5h", remaining_fraction: 0.75 },
        true,
      ),
    ).toBe("5 小时额度剩余")
    expect(
      formatAcpQuotaBucketLabel(
        { id: "gemini-weekly", name: "Weekly Limit Remaining", window: "weekly", remaining_fraction: 0.35 },
        true,
      ),
    ).toBe("每周额度剩余")
    const now = Date.parse("2027-01-01T13:48:00Z")
    expect(formatAcpQuotaReset("2027-01-01T14:40:00Z", true, now)).toBe("52m 后刷新")
    expect(formatAcpQuotaReset("2027-01-03T00:17:05Z", true, now)).toBe("1d 10h 后刷新")
    expect(formatAcpQuotaReset("2027-01-03T00:17:05Z", false, now)).toBe("Refreshes in 1d 10h")
  })

  test("createAcpExternalSession uses fallbackTitle when prompt is empty (image-only send)", () => {
    const session = createAcpExternalSession(
      {
        id: "agy",
        label: "Antigravity (ACP)",
        description: "Antigravity CLI over ACP",
        command: ["agy", "acp"],
        trust: "official",
        available: true,
        configured: false,
      },
      "   ",
      "/workspace/demo",
      { fallbackTitle: "image.png" },
    )
    expect(session.title).toBe("image.png")
  })
})

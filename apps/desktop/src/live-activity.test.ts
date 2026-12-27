import { describe, expect, test } from "bun:test"
import {
  deriveLiveActivityBanner,
  describeToolActivity,
  extractLiveProgressUpdate,
  formatElapsedDuration,
} from "./live-activity"

describe("live-activity", () => {
  test("formats elapsed seconds into compact s and m s labels", () => {
    expect(formatElapsedDuration(0)).toBe("0s")
    expect(formatElapsedDuration(14)).toBe("14s")
    expect(formatElapsedDuration(72)).toBe("1m 12s")
  })

  test("classifies render, bash, edit, and web tools with localized labels", () => {
    expect(describeToolActivity("render_image", "slide.html", true)).toEqual({
      title: "正在渲染图像 (render_image)",
      detail: "slide.html",
    })
    expect(describeToolActivity("bash", "cargo build --release", false)).toEqual({
      title: "Running command",
      detail: "cargo build --release",
    })
  })

  test("extracts live tool.progress output lines and tool_use argument streaming frames", () => {
    const progress = extractLiveProgressUpdate({
      kind: "tool.progress",
      session_id: "ses_1",
      output: "\x1b[32mRendering frame 1\x1b[0m\nRendering frame 2 (80%)",
    } as never)
    expect(progress?.toolOutputLine).toBe("Rendering frame 2 (80%)")

    const toolArgs = extractLiveProgressUpdate({
      kind: "provider.delta",
      session_id: "ses_1",
      data: { delta: { kind: "tool_use.delta", name: "render_image", partial_json: "{\"html\":\"<svg>\"}" } },
    } as never)
    expect(toolArgs?.phase).toBe("tool_args")
    expect(toolArgs?.toolName).toBe("render_image")
    expect(toolArgs?.toolArgBytes).toBeGreaterThan(0)
  })

  test("stays visible during active tool execution, tool-arg streaming, and post-text waits", () => {
    const activeToolBanner = deriveLiveActivityBanner({
      running: true,
      submitting: false,
      activeTools: [
        {
          id: "c1",
          seq: 5,
          tool: "render_image",
          resource: "architecture-card",
          isError: false,
          status: "running",
          kind: "other",
        },
      ],
      livePhase: "waiting",
      liveToolArgBytes: 0,
      liveToolOutputLine: "Rasterizing PNG at 2x...",
      streamingText: "正在生成图片",
      streamingThinking: "",
      elapsedSec: 18,
      isZh: true,
    })
    expect(activeToolBanner?.title).toContain("正在渲染图像")
    expect(activeToolBanner?.outputLine).toBe("Rasterizing PNG at 2x...")
    expect(activeToolBanner?.elapsedLabel).toBe("18s")

    const toolArgsBanner = deriveLiveActivityBanner({
      running: true,
      submitting: false,
      activeTools: [],
      livePhase: "tool_args",
      liveToolName: "render_image",
      liveToolArgBytes: 2400,
      streamingText: "先给你画一张图",
      streamingThinking: "",
      elapsedSec: 25,
      isZh: true,
    })
    expect(toolArgsBanner?.title).toContain("render_image")
    expect(toolArgsBanner?.detail).toContain("2.3 KB")
  })
})

import { describe, expect, test } from "bun:test"
import {
  buildCreatorModePrompt,
  buildSandboxedWidgetSrcDoc,
  builtinStarterWidgets,
  parseWidgetManifestJson,
  removeCreatorWidget,
  upsertCreatorWidget,
} from "./creator-widgets"

describe("creator-widgets", () => {
  test("parses valid widget manifest JSON and clamps height safely", () => {
    const widget = parseWidgetManifestJson(
      JSON.stringify({
        id: "exam-countdown",
        title: "期末倒计时",
        description: "距离高数期末还有几天",
        height: 9999,
        html: "<div>10 days</div>",
      }),
    )
    expect(widget).toBeDefined()
    expect(widget?.id).toBe("exam-countdown")
    expect(widget?.height).toBe(520)

    expect(parseWidgetManifestJson("{bad json")).toBeUndefined()
    expect(parseWidgetManifestJson(JSON.stringify({ title: "no html" }))).toBeUndefined()
  })

  test("upserts, removes, and wraps widgets in themed sandboxed srcDoc", () => {
    const starters = builtinStarterWidgets(true)
    expect(starters.length).toBeGreaterThanOrEqual(2)

    const updated = upsertCreatorWidget(starters, { ...starters[0], title: "定制番茄钟" })
    expect(updated[0]?.title).toBe("定制番茄钟")
    expect(updated).toHaveLength(starters.length)

    const removed = removeCreatorWidget(updated, starters[0].id)
    expect(removed).toHaveLength(starters.length - 1)

    const doc = buildSandboxedWidgetSrcDoc(starters[0], true)
    expect(doc).toContain("<!doctype html>")
    expect(doc).toContain("color-scheme: dark")

    const prompt = buildCreatorModePrompt("做一个课表提醒组件", true)
    expect(prompt).toContain(".miao/widgets/")
    expect(prompt).toContain("做一个课表提醒组件")
  })
})

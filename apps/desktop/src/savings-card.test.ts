import { describe, expect, test } from "bun:test"
import { buildSavingsCardSvg, svgToDataUrl } from "./savings-card"

describe("savings-card", () => {
  test("builds valid XML-escaped SVG containing savings metrics and top models", () => {
    const svg = buildSavingsCardSvg({
      isZh: true,
      periodLabel: "24h",
      dateLabel: "12-27",
      spentLabel: "¥0.20",
      savedLabel: "¥1.32",
      cacheHitPct: 93,
      turns: 52,
      tokensLabel: "2.97m",
      topModels: [
        { name: "deepseek-v4-1-flash <beta> & Co", turns: 48, hitPct: 95 },
        { name: "claude-opus-4-1", turns: 4, hitPct: 81 },
      ],
    })

    expect(svg.startsWith("<svg ")).toBe(true)
    expect(svg.endsWith("</svg>")).toBe(true)
    expect(svg).toContain("miao 省钱战报")
    expect(svg).toContain("¥1.32")
    expect(svg).toContain("93%")
    expect(svg).toContain("deepseek-v4-1-flash &lt;beta&gt; &amp; Co")
    expect(svgToDataUrl(svg).startsWith("data:image/svg+xml;charset=utf-8,")).toBe(true)
  })

  test("handles empty models gracefully in English", () => {
    const svg = buildSavingsCardSvg({
      isZh: false,
      periodLabel: "24h",
      dateLabel: "12-27",
      spentLabel: "$0.00",
      savedLabel: "$0.00",
      turns: 0,
      tokensLabel: "0",
      topModels: [],
    })

    expect(svg).toContain("miao Savings Report")
    expect(svg).toContain("Model breakdown will appear")
  })
})

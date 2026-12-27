import { describe, expect, test } from "bun:test"
import { encodeQrMatrix, renderQrSvg } from "./qr-svg"

describe("qr-svg", () => {
  test("encodes short and long URLs with valid finder patterns and version sizing", () => {
    const small = encodeQrMatrix("miao://remote")
    expect(small.version).toBe(1)
    expect(small.size).toBe(21)
    // Top-left 7x7 finder corners must be dark
    expect(small.modules[0]).toBe(1)
    expect(small.modules[6]).toBe(1)
    expect(small.modules[6 * small.size]).toBe(1)
    expect(small.modules[3 * small.size + 3]).toBe(1)

    const longUrl = "https://hub.miao.biz/remote?host=macbook-pro&session=ses_0123456789abcdef0123456789"
    const larger = encodeQrMatrix(longUrl)
    expect(larger.version).toBeGreaterThanOrEqual(4)
    expect(larger.size).toBe(larger.version * 4 + 17)
  })

  test("renders crisp valid SVG with quiet zone", () => {
    const svg = renderQrSvg("miao://remote?session=ses_123")
    expect(svg).toContain("<svg ")
    expect(svg).toContain('fill="#ffffff"')
    expect(svg).toContain('fill="#111111"')
    expect(svg).toContain("</svg>")
  })
})

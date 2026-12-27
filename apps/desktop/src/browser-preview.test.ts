import { describe, expect, test } from "bun:test"
import {
  VIEWPORT_PRESETS,
  formatElementContextPrompt,
  normalizePreviewUrl,
  parseBrowserSnapshot,
} from "./browser-preview"

describe("browser-preview", () => {
  test("normalizes valid local and HTTPS URLs", () => {
    const local = normalizePreviewUrl("localhost:5173/dashboard")
    expect(local.ok).toBe(true)
    if (local.ok) {
      expect(local.url).toBe("http://localhost:5173/dashboard")
      expect(local.isLoopback).toBe(true)
    }

    const remote = normalizePreviewUrl("https://preview.example.com/app")
    expect(remote.ok).toBe(true)
    if (remote.ok) {
      expect(remote.isLoopback).toBe(false)
    }
  })

  test("rejects non-HTTP(S) schemes", () => {
    const fileUrl = normalizePreviewUrl("file:///etc/passwd")
    expect(fileUrl.ok).toBe(false)
    const jsUrl = normalizePreviewUrl("javascript:alert(1)")
    expect(jsUrl.ok).toBe(false)
  })

  test("refuses silent loopback fallback when active session is remote (ADR §4.2)", () => {
    const blocked = normalizePreviewUrl("http://127.0.0.1:3000", { isRemoteSession: true, isZh: false })
    expect(blocked.ok).toBe(false)
    if (!blocked.ok) {
      expect(blocked.error).toContain("Preview Tunnel")
    }

    const blockedLocalhost = normalizePreviewUrl("localhost:5173", { isRemoteSession: true, isZh: true })
    expect(blockedLocalhost.ok).toBe(false)

    const allowedTunnel = normalizePreviewUrl("https://tunnel.miao.biz/p/abc", { isRemoteSession: true })
    expect(allowedTunnel.ok).toBe(true)
  })

  test("parses resident Chrome pool snapshot elements cleanly", () => {
    const parsed = parseBrowserSnapshot({
      url: "http://localhost:5173/",
      title: "Miao App",
      elements: [
        { tag: "BUTTON", role: "button", selector: "#submit-btn", text: "Save Changes", aria_label: "Save" },
        { tag: "A", selector: "nav > a.docs", text: "Docs", href: "/docs" },
        { tag: "DIV", selector: "" },
      ],
    })
    expect(parsed.url).toBe("http://localhost:5173/")
    expect(parsed.title).toBe("Miao App")
    expect(parsed.elements).toHaveLength(2)
    expect(parsed.elements[0].tag).toBe("button")
    expect(parsed.elements[0].ariaLabel).toBe("Save")
  })

  test("builds structured visual element context chip prompt with screenshot path ref", () => {
    const prompt = formatElementContextPrompt({
      pageUrl: "http://localhost:5173/",
      pageTitle: "Miao App",
      viewport: "mobile",
      element: {
        index: 1,
        tag: "button",
        role: "button",
        selector: "#hero-cta",
        text: "Get Started",
      },
      note: "Increase horizontal padding to 20px and match accent orange.",
      screenshotPath: ".miao/browser-screenshot.png",
      isZh: false,
    })
    expect(prompt).toContain("#hero-cta")
    expect(prompt).toContain("Get Started")
    expect(prompt).toContain(".miao/browser-screenshot.png")
    expect(prompt).toContain("Increase horizontal padding")
    expect(VIEWPORT_PRESETS.map((p) => p.id)).toEqual(["desktop", "tablet", "mobile"])
  })
})

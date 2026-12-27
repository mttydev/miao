/**
 * Pure helpers for the Embedded Browser Preview & Visual Element Picker panel.
 *
 * Enforces ADR (`specs/adr-browser-pool-tunnel.md`) security invariants:
 * - Only `http://` and `https://` preview URLs are accepted.
 * - Remote Sessions MUST NOT silently fall back to local loopback (`localhost` / `127.0.0.1` / `::1`);
 *   without an explicit authenticated Preview Tunnel URL they fail visibly with an actionable error.
 * - Visual context chips reference captured screenshots by workspace file path (managed Blob ref),
 *   never embedding raw base64 payloads into session event frames.
 */

export type ViewportPresetId = "desktop" | "tablet" | "mobile"

export type ViewportPreset = {
  id: ViewportPresetId
  width: number
  height: number
  labelZh: string
  labelEn: string
}

export const VIEWPORT_PRESETS: ReadonlyArray<ViewportPreset> = [
  { id: "desktop", width: 1280, height: 800, labelZh: "桌面", labelEn: "Desktop" },
  { id: "tablet", width: 768, height: 1024, labelZh: "平板", labelEn: "Tablet" },
  { id: "mobile", width: 390, height: 844, labelZh: "手机", labelEn: "Mobile" },
]

export type LocalDevPort = {
  port: number
  pid: number
  process: string
  url: string
}

export type BrowserPickedElement = {
  index: number
  tag: string
  role?: string
  selector: string
  text: string
  href?: string
  placeholder?: string
  ariaLabel?: string
}

export type BrowserSnapshotSummary = {
  url: string
  title: string
  elements: BrowserPickedElement[]
}

export type NormalizedPreviewUrl =
  | { ok: true; url: string; isLoopback: boolean }
  | { ok: false; error: string }

function isLoopbackHost(hostname: string): boolean {
  const lower = hostname.toLowerCase().replace(/^\[|\]$/g, "")
  if (lower === "localhost" || lower === "127.0.0.1" || lower === "::1" || lower === "0.0.0.0") {
    return true
  }
  if (lower.endsWith(".localhost")) return true
  if (/^127\.\d{1,3}\.\d{1,3}\.\d{1,3}$/.test(lower)) return true
  return false
}

/**
 * Normalize and validate an operator-supplied preview URL.
 * Rejects non-HTTP(S) schemes and enforces the ADR remote-tunnel rule:
 * remote sessions cannot silently fall back to the local machine's loopback.
 */
export function normalizePreviewUrl(
  raw: string,
  options?: { isRemoteSession?: boolean; isZh?: boolean },
): NormalizedPreviewUrl {
  const trimmed = raw.trim()
  const isZh = options?.isZh ?? false
  if (!trimmed) {
    return {
      ok: false,
      error: isZh ? "请输入本地或远端预览地址（http:// 或 https://）" : "Enter a preview URL (http:// or https://)",
    }
  }
  const candidate = /^[a-z][a-z0-9+.-]*:\/\//i.test(trimmed) ? trimmed : `http://${trimmed}`
  let parsed: URL
  try {
    parsed = new URL(candidate)
  } catch {
    return {
      ok: false,
      error: isZh ? `无效的预览地址：${trimmed}` : `Invalid preview URL: ${trimmed}`,
    }
  }
  if (parsed.protocol !== "http:" && parsed.protocol !== "https:") {
    return {
      ok: false,
      error: isZh ? "仅支持 http:// 或 https:// 预览地址" : "Only http:// and https:// URLs are supported",
    }
  }
  const loopback = isLoopbackHost(parsed.hostname)
  if (options?.isRemoteSession && loopback) {
    return {
      ok: false,
      error: isZh
        ? "当前会话位于远端环境，已拒绝静默回退到本机 loopback；请配置已鉴权的 Preview Tunnel 地址后再预览。"
        : "Active session is remote: refused silent fallback to local loopback. Configure an authenticated Preview Tunnel URL instead.",
    }
  }
  return { ok: true, url: parsed.toString(), isLoopback: loopback }
}

/** Parse the JSON output of `browser_use` (`action: "snapshot"`) into structured pickable elements. */
export function parseBrowserSnapshot(raw: unknown): BrowserSnapshotSummary {
  const obj = raw && typeof raw === "object" ? (raw as Record<string, unknown>) : {}
  const url = typeof obj.url === "string" ? obj.url : ""
  const title = typeof obj.title === "string" ? obj.title : ""
  const list = Array.isArray(obj.elements) ? obj.elements : []
  const elements: BrowserPickedElement[] = []
  for (let idx = 0; idx < list.length; idx += 1) {
    const item = list[idx]
    if (!item || typeof item !== "object") continue
    const rec = item as Record<string, unknown>
    const selector = typeof rec.selector === "string" ? rec.selector.trim() : ""
    if (!selector) continue
    elements.push({
      index: idx + 1,
      tag: typeof rec.tag === "string" ? rec.tag.toLowerCase() : "el",
      role: typeof rec.role === "string" && rec.role.trim() ? rec.role.trim() : undefined,
      selector,
      text: typeof rec.text === "string" ? rec.text.trim().slice(0, 140) : "",
      href: typeof rec.href === "string" && rec.href.trim() ? rec.href.trim() : undefined,
      placeholder:
        typeof rec.placeholder === "string" && rec.placeholder.trim() ? rec.placeholder.trim() : undefined,
      ariaLabel:
        typeof rec.aria_label === "string" && rec.aria_label.trim()
          ? rec.aria_label.trim()
          : typeof rec.ariaLabel === "string" && rec.ariaLabel.trim()
            ? rec.ariaLabel.trim()
            : undefined,
    })
  }
  return { url, title, elements }
}

/**
 * Format a picked UI element (plus optional workspace screenshot path & operator note)
 * as a concise Visual Context Chip prompt for the active coding agent.
 */
export function formatElementContextPrompt(input: {
  pageUrl: string
  pageTitle?: string
  element?: BrowserPickedElement
  note: string
  screenshotPath?: string
  viewport?: ViewportPresetId
  isZh: boolean
}): string {
  const lines: string[] = [
    input.isZh
      ? "请根据下方浏览器预览中拾取的页面元素与标注修改对应前端代码："
      : "Please update the frontend code for the UI element picked from the embedded browser preview:",
    "",
    `- **URL**: ${input.pageUrl}`,
  ]
  if (input.pageTitle) lines.push(`- **Title**: ${input.pageTitle}`)
  if (input.viewport) lines.push(`- **Viewport**: ${input.viewport}`)
  if (input.element) {
    lines.push(`- **Selector**: \`${input.element.selector}\``)
    const meta = [input.element.tag, input.element.role ? `role=${input.element.role}` : ""]
      .filter(Boolean)
      .join(" · ")
    if (meta) lines.push(`- **Element**: \`${meta}\``)
    if (input.element.text) lines.push(`- **Text**: "${input.element.text}"`)
    if (input.element.ariaLabel) lines.push(`- **Aria**: "${input.element.ariaLabel}"`)
    if (input.element.href) lines.push(`- **Href**: ${input.element.href}`)
  }
  if (input.screenshotPath) {
    lines.push(`- **Screenshot**: \`${input.screenshotPath}\``)
  }
  const cleanedNote = input.note.trim()
  if (cleanedNote) {
    lines.push("")
    lines.push(input.isZh ? `### 修改要求\n${cleanedNote}` : `### Requested Change\n${cleanedNote}`)
  }
  return lines.join("\n")
}

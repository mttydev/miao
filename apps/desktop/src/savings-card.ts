export type SavingsCardModelRow = {
  name: string
  turns: number
  hitPct?: number
}

export type SavingsCardData = {
  isZh: boolean
  periodLabel: string
  dateLabel: string
  spentLabel: string
  savedLabel: string
  cacheHitPct?: number
  turns: number
  tokensLabel: string
  topModels: SavingsCardModelRow[]
}

function escapeXml(value: string): string {
  return value
    .replaceAll("&", "&amp;")
    .replaceAll("<", "&lt;")
    .replaceAll(">", "&gt;")
    .replaceAll('"', "&quot;")
    .replaceAll("'", "&apos;")
}

function truncateLabel(value: string, max = 34): string {
  return value.length > max ? `${value.slice(0, max - 1)}…` : value
}

export function buildSavingsCardSvg(data: SavingsCardData): string {
  const title = data.isZh ? "miao 省钱战报" : "miao Savings Report"
  const subtitle = data.isZh
    ? "原生 Rust 引擎 · 自动提示缓存与上下文裁剪"
    : "Native Rust Engine · Automatic Prompt Cache & Context Compaction"
  const savedHeading = data.isZh ? "缓存已省下" : "Saved by Cache"
  const spentHeading = data.isZh ? "实际实付" : "Actual Spend"
  const hitHeading = data.isZh ? "缓存命中率" : "Cache Hit Rate"
  const turnsHeading = data.isZh ? "对话轮次" : "Turns"
  const tokensHeading = data.isZh ? "处理 Token" : "Tokens"
  const modelsHeading = data.isZh ? "主力模型" : "Top Models"
  const footerText = "miao.biz  ·  github.com/mttydev/miao"
  const hitDisplay = data.cacheHitPct !== undefined ? `${data.cacheHitPct}%` : "—"

  const models = data.topModels.slice(0, 3)
  const modelRows = models
    .map((row, idx) => {
      const y = 376 + idx * 30
      const hitTag = row.hitPct !== undefined ? `${row.hitPct}%` : "—"
      const turnsTag = data.isZh ? `${row.turns} 轮` : `${row.turns}t`
      return [
        `<rect x="44" y="${y - 19}" width="752" height="24" rx="8" fill="#F6F1EA"/>`,
        `<text x="58" y="${y - 3}" fill="#2A2420" font-size="13" font-family="ui-monospace, SFMono-Regular, Menlo, monospace">${escapeXml(truncateLabel(row.name, 42))}</text>`,
        `<text x="688" y="${y - 3}" text-anchor="end" fill="#7D7268" font-size="12" font-family="ui-monospace, SFMono-Regular, Menlo, monospace">${escapeXml(turnsTag)}</text>`,
        `<text x="780" y="${y - 3}" text-anchor="end" fill="#D45233" font-size="12" font-weight="700" font-family="ui-monospace, SFMono-Regular, Menlo, monospace">${escapeXml(hitTag)}</text>`,
      ].join("")
    })
    .join("")

  const emptyModelsNote =
    models.length === 0
      ? `<text x="44" y="380" fill="#8C8177" font-size="13" font-family="-apple-system, BlinkMacSystemFont, 'Segoe UI', sans-serif">${escapeXml(
          data.isZh ? "开始对话后自动记录各模型缓存命中与节省明细" : "Model breakdown will appear after your first turns",
        )}</text>`
      : ""

  return [
    `<svg xmlns="http://www.w3.org/2000/svg" width="840" height="520" viewBox="0 0 840 520">`,
    `<defs>`,
    `<linearGradient id="bg" x1="0" y1="0" x2="1" y2="1">`,
    `<stop offset="0%" stop-color="#FDFBF7"/>`,
    `<stop offset="100%" stop-color="#F7EFE6"/>`,
    `</linearGradient>`,
    `<linearGradient id="hero" x1="0" y1="0" x2="1" y2="1">`,
    `<stop offset="0%" stop-color="#D45233"/>`,
    `<stop offset="100%" stop-color="#B93F23"/>`,
    `</linearGradient>`,
    `</defs>`,
    `<rect width="840" height="520" rx="28" fill="url(#bg)"/>`,
    `<rect x="1" y="1" width="838" height="518" rx="27" fill="none" stroke="#E7DDD2" stroke-width="2"/>`,
    // Header
    `<rect x="44" y="36" width="40" height="40" rx="12" fill="url(#hero)"/>`,
    `<text x="64" y="63" text-anchor="middle" fill="#FFFFFF" font-size="22" font-weight="800" font-family="-apple-system, BlinkMacSystemFont, 'Segoe UI', sans-serif">m</text>`,
    `<text x="98" y="54" fill="#1F1A17" font-size="22" font-weight="800" font-family="-apple-system, BlinkMacSystemFont, 'Segoe UI', sans-serif">${escapeXml(title)}</text>`,
    `<text x="98" y="75" fill="#7D7268" font-size="12.5" font-family="-apple-system, BlinkMacSystemFont, 'Segoe UI', sans-serif">${escapeXml(subtitle)}</text>`,
    `<rect x="650" y="38" width="146" height="32" rx="16" fill="#FFFFFF" stroke="#E7DDD2"/>`,
    `<text x="723" y="59" text-anchor="middle" fill="#5D534A" font-size="12" font-weight="600" font-family="ui-monospace, SFMono-Regular, Menlo, monospace">${escapeXml(`${data.periodLabel} · ${data.dateLabel}`)}</text>`,
    // Hero Savings Card
    `<rect x="44" y="102" width="490" height="148" rx="20" fill="url(#hero)"/>`,
    `<text x="70" y="138" fill="#FFE6DE" font-size="13" font-weight="600" font-family="-apple-system, BlinkMacSystemFont, 'Segoe UI', sans-serif">${escapeXml(savedHeading)}</text>`,
    `<text x="70" y="204" fill="#FFFFFF" font-size="54" font-weight="800" font-family="ui-monospace, SFMono-Regular, Menlo, monospace">${escapeXml(data.savedLabel)}</text>`,
    `<text x="70" y="232" fill="#FFD6CA" font-size="13" font-family="-apple-system, BlinkMacSystemFont, 'Segoe UI', sans-serif">${escapeXml(`${spentHeading}: ${data.spentLabel}`)}</text>`,
    // Cache Hit Hero Card
    `<rect x="552" y="102" width="244" height="148" rx="20" fill="#FFFFFF" stroke="#E7DDD2"/>`,
    `<text x="576" y="138" fill="#7D7268" font-size="13" font-weight="600" font-family="-apple-system, BlinkMacSystemFont, 'Segoe UI', sans-serif">${escapeXml(hitHeading)}</text>`,
    `<text x="576" y="204" fill="#D45233" font-size="52" font-weight="800" font-family="ui-monospace, SFMono-Regular, Menlo, monospace">${escapeXml(hitDisplay)}</text>`,
    `<text x="576" y="232" fill="#8C8177" font-size="12" font-family="-apple-system, BlinkMacSystemFont, 'Segoe UI', sans-serif">${escapeXml(data.isZh ? "重复上下文直接命中缓存" : "Repeated prompt tokens cached")}</text>`,
    // Secondary Metrics Row
    `<rect x="44" y="268" width="240" height="58" rx="14" fill="#FFFFFF" stroke="#E7DDD2"/>`,
    `<text x="64" y="290" fill="#8C8177" font-size="11.5" font-family="-apple-system, BlinkMacSystemFont, 'Segoe UI', sans-serif">${escapeXml(spentHeading)}</text>`,
    `<text x="64" y="314" fill="#1F1A17" font-size="20" font-weight="700" font-family="ui-monospace, SFMono-Regular, Menlo, monospace">${escapeXml(data.spentLabel)}</text>`,
    `<rect x="300" y="268" width="240" height="58" rx="14" fill="#FFFFFF" stroke="#E7DDD2"/>`,
    `<text x="320" y="290" fill="#8C8177" font-size="11.5" font-family="-apple-system, BlinkMacSystemFont, 'Segoe UI', sans-serif">${escapeXml(turnsHeading)}</text>`,
    `<text x="320" y="314" fill="#1F1A17" font-size="20" font-weight="700" font-family="ui-monospace, SFMono-Regular, Menlo, monospace">${escapeXml(data.turns.toLocaleString())}</text>`,
    `<rect x="556" y="268" width="240" height="58" rx="14" fill="#FFFFFF" stroke="#E7DDD2"/>`,
    `<text x="576" y="290" fill="#8C8177" font-size="11.5" font-family="-apple-system, BlinkMacSystemFont, 'Segoe UI', sans-serif">${escapeXml(tokensHeading)}</text>`,
    `<text x="576" y="314" fill="#1F1A17" font-size="20" font-weight="700" font-family="ui-monospace, SFMono-Regular, Menlo, monospace">${escapeXml(data.tokensLabel)}</text>`,
    // Models Breakdown
    `<text x="44" y="348" fill="#7D7268" font-size="12" font-weight="700" font-family="-apple-system, BlinkMacSystemFont, 'Segoe UI', sans-serif">${escapeXml(modelsHeading)}</text>`,
    modelRows,
    emptyModelsNote,
    // Footer
    `<line x1="44" y1="468" x2="796" y2="468" stroke="#E7DDD2" stroke-width="1"/>`,
    `<text x="44" y="494" fill="#8C8177" font-size="12" font-family="ui-monospace, SFMono-Regular, Menlo, monospace">${escapeXml(footerText)}</text>`,
    `<text x="796" y="494" text-anchor="end" fill="#B9A99C" font-size="11.5" font-family="-apple-system, BlinkMacSystemFont, 'Segoe UI', sans-serif">${escapeXml(data.isZh ? "开源 · 不绑模型 · 跨端同步" : "Open Source · Model Agnostic · Multi-Device")}</text>`,
    `</svg>`,
  ].join("")
}

export function svgToDataUrl(svg: string): string {
  return `data:image/svg+xml;charset=utf-8,${encodeURIComponent(svg)}`
}

export async function renderSavingsCardPngBlob(svg: string, scale = 2): Promise<Blob> {
  const img = new Image()
  img.decoding = "async"
  const loaded = new Promise<void>((resolve, reject) => {
    img.onload = () => resolve()
    img.onerror = () => reject(new Error("Failed to render savings card image"))
  })
  img.src = svgToDataUrl(svg)
  await loaded

  const canvas = document.createElement("canvas")
  canvas.width = 840 * scale
  canvas.height = 520 * scale
  const ctx = canvas.getContext("2d")
  if (!ctx) throw new Error("Canvas 2D context unavailable")
  ctx.scale(scale, scale)
  ctx.drawImage(img, 0, 0, 840, 520)

  const blob = await new Promise<Blob | null>((resolve) => canvas.toBlob(resolve, "image/png"))
  if (!blob) throw new Error("PNG export failed")
  return blob
}

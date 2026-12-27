export type PreviewKind = "pdf" | "docx" | "xlsx" | "pptx" | "csv" | "image" | "text"

export type DocumentPreview =
  | { kind: "pdf"; path: string; dataUrl: string }
  | { kind: "image"; path: string; dataUrl: string }
  | { kind: "docx"; path: string; paragraphs: string[] }
  | { kind: "pptx"; path: string; slides: Array<{ index: number; lines: string[] }> }
  | { kind: "xlsx" | "csv"; path: string; sheetName: string; rows: string[][] }
  | { kind: "text"; path: string; content: string }

const PREVIEWABLE_EXTENSIONS: Record<string, PreviewKind> = {
  pdf: "pdf",
  docx: "docx",
  xlsx: "xlsx",
  pptx: "pptx",
  csv: "csv",
  tsv: "csv",
  png: "image",
  jpg: "image",
  jpeg: "image",
  webp: "image",
  gif: "image",
  svg: "image",
  md: "text",
  markdown: "text",
  txt: "text",
  json: "text",
  html: "text",
}

export function detectPreviewKind(filePath: string): PreviewKind | undefined {
  const clean = filePath.trim().split(/[?#]/)[0] ?? ""
  const dot = clean.lastIndexOf(".")
  if (dot < 0 || dot === clean.length - 1) return undefined
  const ext = clean.slice(dot + 1).toLowerCase()
  return PREVIEWABLE_EXTENSIONS[ext]
}

export function isRichDocumentPath(filePath: string): boolean {
  const kind = detectPreviewKind(filePath)
  return kind === "pdf" || kind === "docx" || kind === "xlsx" || kind === "pptx" || kind === "csv" || kind === "image"
}

export function mimeTypeForPath(filePath: string): string {
  const ext = (filePath.split(".").pop() ?? "").toLowerCase()
  if (ext === "pdf") return "application/pdf"
  if (ext === "png") return "image/png"
  if (ext === "jpg" || ext === "jpeg") return "image/jpeg"
  if (ext === "webp") return "image/webp"
  if (ext === "gif") return "image/gif"
  if (ext === "svg") return "image/svg+xml"
  return "application/octet-stream"
}

/** Parses RFC-4180 CSV or TSV into bounded rows for instant table preview. */
export function parseDelimitedTable(text: string, delimiter = ",", maxRows = 200): string[][] {
  const rows: string[][] = []
  let row: string[] = []
  let cell = ""
  let inQuotes = false

  for (let i = 0; i < text.length; i += 1) {
    const ch = text[i]
    if (inQuotes) {
      if (ch === '"' && text[i + 1] === '"') {
        cell += '"'
        i += 1
        continue
      }
      if (ch === '"') {
        inQuotes = false
        continue
      }
      cell += ch
      continue
    }
    if (ch === '"') {
      inQuotes = true
      continue
    }
    if (ch === delimiter) {
      row.push(cell.trim())
      cell = ""
      continue
    }
    if (ch === "\r" || ch === "\n") {
      if (ch === "\r" && text[i + 1] === "\n") i += 1
      row.push(cell.trim())
      if (row.some((v) => v.length > 0)) rows.push(row)
      if (rows.length >= maxRows) return rows
      row = []
      cell = ""
      continue
    }
    cell += ch
  }
  if (cell.length > 0 || row.length > 0) {
    row.push(cell.trim())
    if (row.some((v) => v.length > 0)) rows.push(row)
  }
  return rows.slice(0, maxRows)
}

function safeFromCodePoint(cp: number): string {
  if (!Number.isInteger(cp) || cp < 0 || cp > 0x10ffff) return ""
  return String.fromCodePoint(cp)
}

function decodeXmlEntities(text: string): string {
  return text
    .replaceAll("&amp;", "&")
    .replaceAll("&lt;", "<")
    .replaceAll("&gt;", ">")
    .replaceAll("&quot;", '"')
    .replaceAll("&apos;", "'")
    .replace(/&#(\d+);/g, (_, code) => safeFromCodePoint(Number(code)))
    .replace(/&#x([0-9a-f]+);/gi, (_, hex) => safeFromCodePoint(parseInt(hex, 16)))
}

const MAX_ZIP_ENTRY_BYTES = 10 * 1024 * 1024
const MAX_ZIP_TOTAL_BYTES = 32 * 1024 * 1024

async function inflateRawBytes(compressed: Uint8Array, maxBytes = MAX_ZIP_ENTRY_BYTES): Promise<Uint8Array> {
  const ds = new DecompressionStream("deflate-raw")
  const writer = ds.writable.getWriter()
  const copy = new Uint8Array(compressed.byteLength)
  copy.set(compressed)
  void writer.write(copy)
  void writer.close()
  const chunks: Uint8Array[] = []
  let total = 0
  const reader = ds.readable.getReader()
  while (true) {
    const { value, done } = await reader.read()
    if (done) break
    if (value) {
      total += value.byteLength
      if (total > maxBytes) {
        await reader.cancel().catch(() => {})
        throw new Error("ZIP entry exceeds safe inflation size limit")
      }
      chunks.push(value)
    }
  }
  const out = new Uint8Array(total)
  let offset = 0
  for (const part of chunks) {
    out.set(part, offset)
    offset += part.byteLength
  }
  return out
}

/**
 * Pure-JS ZIP central-directory reader for OOXML Office packages (`.docx`, `.xlsx`, `.pptx`).
 * Supports stored (method 0) and deflate-raw (method 8) entries with zero external dependencies.
 */
export async function readZipEntries(
  bytes: Uint8Array,
  match?: (name: string) => boolean,
): Promise<Map<string, Uint8Array>> {
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength)
  // Locate End of Central Directory (0x06054b50) scanning backwards from the end.
  let eocdOffset = -1
  const minPos = Math.max(0, bytes.byteLength - 65557)
  for (let pos = bytes.byteLength - 22; pos >= minPos; pos -= 1) {
    if (view.getUint32(pos, true) === 0x06054b50) {
      eocdOffset = pos
      break
    }
  }
  if (eocdOffset < 0) throw new Error("Not a valid ZIP / Office archive")

  const cdEntries = view.getUint16(eocdOffset + 10, true)
  const cdOffset = view.getUint32(eocdOffset + 16, true)
  const decoder = new TextDecoder("utf-8")
  const files = new Map<string, Uint8Array>()

  let ptr = cdOffset
  let totalBytes = 0
  for (let i = 0; i < cdEntries && ptr + 46 <= bytes.byteLength; i += 1) {
    if (view.getUint32(ptr, true) !== 0x02014b50) break
    const method = view.getUint16(ptr + 10, true)
    const compSize = view.getUint32(ptr + 20, true)
    const nameLen = view.getUint16(ptr + 28, true)
    const extraLen = view.getUint16(ptr + 30, true)
    const commentLen = view.getUint16(ptr + 32, true)
    const localHeaderOffset = view.getUint32(ptr + 42, true)
    const name = decoder.decode(bytes.subarray(ptr + 46, ptr + 46 + nameLen))
    ptr += 46 + nameLen + extraLen + commentLen

    if (match && !match(name)) continue
    if (localHeaderOffset + 30 > bytes.byteLength) continue
    const localNameLen = view.getUint16(localHeaderOffset + 26, true)
    const localExtraLen = view.getUint16(localHeaderOffset + 28, true)
    const dataStart = localHeaderOffset + 30 + localNameLen + localExtraLen
    const rawSlice = bytes.subarray(dataStart, dataStart + compSize)
    if (method === 0) {
      if (rawSlice.byteLength > MAX_ZIP_ENTRY_BYTES || totalBytes + rawSlice.byteLength > MAX_ZIP_TOTAL_BYTES) {
        continue
      }
      totalBytes += rawSlice.byteLength
      files.set(name, rawSlice)
    } else if (method === 8) {
      try {
        const remaining = Math.min(MAX_ZIP_ENTRY_BYTES, MAX_ZIP_TOTAL_BYTES - totalBytes)
        if (remaining <= 0) break
        const inflated = await inflateRawBytes(rawSlice, remaining)
        totalBytes += inflated.byteLength
        files.set(name, inflated)
      } catch {
        // Ignore corrupted or oversized optional entries
      }
    }
  }
  return files
}

export function extractDocxParagraphs(documentXml: string): string[] {
  const paragraphs: string[] = []
  const pMatches = documentXml.match(/<w:p\b[^>]*>[\s\S]*?<\/w:p>/g) ?? []
  for (const p of pMatches) {
    const texts = Array.from(p.matchAll(/<w:t(?:\s+[^>]*)?>([\s\S]*?)<\/w:t>/g)).map((m) =>
      decodeXmlEntities(m[1] ?? ""),
    )
    const line = texts.join("").trim()
    if (line) paragraphs.push(line)
  }
  return paragraphs
}

export function extractPptxSlideLines(slideXml: string): string[] {
  const lines: string[] = []
  const pMatches = slideXml.match(/<a:p\b[^>]*>[\s\S]*?<\/a:p>/g) ?? []
  for (const p of pMatches) {
    const texts = Array.from(p.matchAll(/<a:t>([\s\S]*?)<\/a:t>/g)).map((m) =>
      decodeXmlEntities(m[1] ?? ""),
    )
    const line = texts.join("").trim()
    if (line) lines.push(line)
  }
  return lines
}

export function extractXlsxRows(sheetXml: string, sharedStringsXml?: string, maxRows = 150): string[][] {
  const shared: string[] = []
  if (sharedStringsXml) {
    const siMatches = sharedStringsXml.match(/<si\b[^>]*>[\s\S]*?<\/si>/g) ?? []
    for (const si of siMatches) {
      const texts = Array.from(si.matchAll(/<t(?:\s+[^>]*)?>([\s\S]*?)<\/t>/g)).map((m) =>
        decodeXmlEntities(m[1] ?? ""),
      )
      shared.push(texts.join(""))
    }
  }

  const rows: string[][] = []
  const rowMatches = sheetXml.match(/<row\b[^>]*>[\s\S]*?<\/row>/g) ?? []
  for (const rowXml of rowMatches.slice(0, maxRows)) {
    const cells: string[] = []
    const cellMatches = rowXml.match(/<c\b[^>]*>[\s\S]*?<\/c>/g) ?? []
    for (const cellXml of cellMatches) {
      const typeMatch = cellXml.match(/\bt="([^"]+)"/)
      const cellType = typeMatch?.[1] ?? ""
      if (cellType === "inlineStr") {
        const t = Array.from(cellXml.matchAll(/<t(?:\s+[^>]*)?>([\s\S]*?)<\/t>/g))
          .map((m) => decodeXmlEntities(m[1] ?? ""))
          .join("")
        cells.push(t)
        continue
      }
      const valMatch = cellXml.match(/<v>([\s\S]*?)<\/v>/)
      const raw = valMatch?.[1] ?? ""
      if (cellType === "s") {
        const idx = Number(raw)
        cells.push(Number.isFinite(idx) && shared[idx] !== undefined ? shared[idx] : raw)
      } else {
        cells.push(decodeXmlEntities(raw))
      }
    }
    if (cells.some((c) => c.trim().length > 0)) rows.push(cells)
  }
  return rows
}

export function base64ToBytes(base64: string): Uint8Array {
  const bin = atob(base64)
  const out = new Uint8Array(bin.length)
  for (let i = 0; i < bin.length; i += 1) out[i] = bin.charCodeAt(i)
  return out
}

export async function parseDocumentPreviewFromBase64(
  path: string,
  base64: string,
): Promise<DocumentPreview> {
  const kind = detectPreviewKind(path) ?? "text"
  if (kind === "pdf" || kind === "image") {
    return {
      kind,
      path,
      dataUrl: `data:${mimeTypeForPath(path)};base64,${base64}`,
    }
  }

  const bytes = base64ToBytes(base64)
  const decoder = new TextDecoder("utf-8")

  if (kind === "csv") {
    const delimiter = path.toLowerCase().endsWith(".tsv") ? "\t" : ","
    return {
      kind: "csv",
      path,
      sheetName: path.split(/[\\/]/).pop() || "table",
      rows: parseDelimitedTable(decoder.decode(bytes), delimiter),
    }
  }

  if (kind === "docx") {
    const entries = await readZipEntries(bytes, (name) => name === "word/document.xml")
    const xmlBytes = entries.get("word/document.xml")
    const paragraphs = xmlBytes ? extractDocxParagraphs(decoder.decode(xmlBytes)) : []
    return { kind: "docx", path, paragraphs }
  }

  if (kind === "pptx") {
    const entries = await readZipEntries(bytes, (name) => /^ppt\/slides\/slide\d+\.xml$/i.test(name))
    const slideKeys = Array.from(entries.keys())
      .filter((key) => /^ppt\/slides\/slide\d+\.xml$/i.test(key))
      .sort((a, b) => {
        const na = Number(a.match(/slide(\d+)\.xml/i)?.[1] ?? 0)
        const nb = Number(b.match(/slide(\d+)\.xml/i)?.[1] ?? 0)
        return na - nb
      })
    const slides = slideKeys.map((key, idx) => ({
      index: idx + 1,
      lines: extractPptxSlideLines(decoder.decode(entries.get(key)!)),
    }))
    return { kind: "pptx", path, slides }
  }

  if (kind === "xlsx") {
    const entries = await readZipEntries(
      bytes,
      (name) => name === "xl/sharedStrings.xml" || /^xl\/worksheets\/sheet\d+\.xml$/i.test(name),
    )
    const sharedBytes = entries.get("xl/sharedStrings.xml")
    const sheetKey =
      Array.from(entries.keys())
        .filter((key) => /^xl\/worksheets\/sheet\d+\.xml$/i.test(key))
        .sort()[0] ?? "xl/worksheets/sheet1.xml"
    const sheetBytes = entries.get(sheetKey)
    const rows = sheetBytes
      ? extractXlsxRows(decoder.decode(sheetBytes), sharedBytes ? decoder.decode(sharedBytes) : undefined)
      : []
    return { kind: "xlsx", path, sheetName: "Sheet1", rows }
  }

  return {
    kind: "text",
    path,
    content: decoder.decode(bytes).slice(0, 64_000),
  }
}

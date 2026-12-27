import { parseDocumentPreviewFromBase64 } from "./doc-preview"

export type DesktopAttachment = {
  name: string
  mime: string
  size?: number
  data?: string
  localPath?: string
  extractedText?: string
  inlineText?: string
}

export type AttachmentFailure =
  | "too_many"
  | "inline_budget"
  | "image_too_large"
  | "image_input_too_large"
  | "image_unreadable"
  | "attachment_too_large"
  | "unsupported"
  | "read_failed"

export class AttachmentError extends Error {
  constructor(
    readonly code: AttachmentFailure,
    readonly detail?: string,
  ) {
    super(code)
  }
}

export const MAX_ATTACHMENTS = 8
export const IMAGE_MAX_EDGE = 2000
export const IMAGE_TARGET_RAW_BYTES = 3_750_000
export const IMAGE_MAX_BASE64_BYTES = 5 * 1024 * 1024
export const IMAGE_INPUT_MAX_BYTES = 32 * 1024 * 1024
export const INLINE_PDF_MAX_BYTES = 8 * 1024 * 1024
export const INLINE_TEXT_MAX_BYTES = 512 * 1024
export const TOTAL_INLINE_BASE64_BYTES = 24 * 1024 * 1024
export const MAX_LOCAL_ATTACHMENT_BYTES = 100 * 1024 * 1024
export const OFFICE_EXTRACT_MAX_BYTES = 32 * 1024 * 1024

const INLINE_IMAGE_MIMES = new Set(["image/png", "image/jpeg", "image/gif", "image/webp"])
const EXTRACTABLE_OFFICE_MIMES = new Set([
  "application/vnd.openxmlformats-officedocument.presentationml.presentation",
  "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
  "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
])
const EXTENSION_MIMES: Record<string, string> = {
  ".pdf": "application/pdf",
  ".png": "image/png",
  ".jpg": "image/jpeg",
  ".jpeg": "image/jpeg",
  ".gif": "image/gif",
  ".webp": "image/webp",
  ".docx": "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
  ".xlsx": "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
  ".pptx": "application/vnd.openxmlformats-officedocument.presentationml.presentation",
  ".doc": "application/msword",
  ".xls": "application/vnd.ms-excel",
  ".ppt": "application/vnd.ms-powerpoint",
}

const TEXT_EXTENSIONS = new Set([".txt", ".md", ".markdown", ".json", ".yaml", ".yml", ".toml", ".xml", ".log", ".csv"])
const OFFICE_TEXT_MAX_CHARS = 100_000

export function inferAttachmentMime(name: string, browserMime: string): string {
  const trimmed = browserMime.trim()
  if (trimmed) return trimmed
  const lower = name.toLowerCase()
  const dot = lower.lastIndexOf(".")
  const ext = dot >= 0 ? lower.slice(dot) : ""
  if (TEXT_EXTENSIONS.has(ext)) return "text/plain"
  return EXTENSION_MIMES[ext] ?? "application/octet-stream"
}

export function isInlineImageMime(mime: string): boolean {
  return INLINE_IMAGE_MIMES.has(mime)
}

export function isExtractableOfficeMime(mime: string): boolean {
  return EXTRACTABLE_OFFICE_MIMES.has(mime)
}

export function classifyDesktopAttachment(file: { name: string; type: string; size: number }): {
  mode: "inline" | "local_file"
  mime: string
} {
  const mime = inferAttachmentMime(file.name, file.type)
  if (isInlineImageMime(mime)) return { mode: "inline", mime }
  if (mime === "application/pdf" && file.size <= INLINE_PDF_MAX_BYTES) return { mode: "inline", mime }
  if (mime.startsWith("text/") && file.size <= INLINE_TEXT_MAX_BYTES) return { mode: "inline", mime }
  return { mode: "local_file", mime }
}

export function base64ByteLength(data: string): number {
  const padding = data.endsWith("==") ? 2 : data.endsWith("=") ? 1 : 0
  return Math.max(0, Math.floor((data.length * 3) / 4) - padding)
}

export function base64EncodedLength(rawBytes: number): number {
  return Math.ceil(rawBytes / 3) * 4
}

export function bytesToBase64(bytes: Uint8Array): string {
  let binary = ""
  const chunk = 0x8000
  for (let offset = 0; offset < bytes.length; offset += chunk) {
    binary += String.fromCharCode(...bytes.subarray(offset, offset + chunk))
  }
  return btoa(binary)
}

export function utf8ToBase64(text: string): string {
  return bytesToBase64(new TextEncoder().encode(text))
}

export function fitImageDimensions(width: number, height: number, maxEdge = IMAGE_MAX_EDGE): [number, number] {
  const longest = Math.max(width, height)
  if (longest <= maxEdge) return [width, height]
  const scale = maxEdge / longest
  return [Math.max(1, Math.round(width * scale)), Math.max(1, Math.round(height * scale))]
}

export function attachmentInlineBase64Bytes(item: DesktopAttachment): number {
  if (typeof item.data === "string") return item.data.length
  if (item.extractedText) return base64EncodedLength(new TextEncoder().encode(item.extractedText).byteLength)
  return 0
}

export function attachmentBatchError(
  existing: DesktopAttachment[],
  incoming: DesktopAttachment[],
): AttachmentFailure | undefined {
  if (existing.length + incoming.length > MAX_ATTACHMENTS) return "too_many"
  const total = [...existing, ...incoming].reduce((sum, item) => sum + attachmentInlineBase64Bytes(item), 0)
  if (total > TOTAL_INLINE_BASE64_BYTES) return "inline_budget"
  return undefined
}

export async function extractOfficeText(name: string, base64: string): Promise<string | undefined> {
  const preview = await parseDocumentPreviewFromBase64(name, base64)
  if (preview.kind === "docx") return clipOfficeText(preview.paragraphs.join("\n"))
  if (preview.kind === "pptx") {
    return clipOfficeText(
      preview.slides.map((slide) => `--- slide ${slide.index} ---\n${slide.lines.join("\n")}`).join("\n"),
    )
  }
  if (preview.kind === "xlsx") return clipOfficeText(preview.rows.map((row) => row.join("\t")).join("\n"))
  return undefined
}

function clipOfficeText(text: string): string | undefined {
  const trimmed = text.trim()
  if (!trimmed) return undefined
  if (trimmed.length <= OFFICE_TEXT_MAX_CHARS) return trimmed
  return `${trimmed.slice(0, OFFICE_TEXT_MAX_CHARS)}\n[truncated]`
}

export function composePromptWithLocalAttachments(
  prompt: string,
  localFiles: Array<{ name: string; localPath: string }>,
): string {
  if (localFiles.length === 0) return prompt
  const lines = localFiles.map((file) => `[文件: ${file.localPath}]`)
  const body = prompt.trim()
  return body ? `${lines.join("\n")}\n\n${body}` : lines.join("\n")
}

const LOCAL_ATTACHMENT_LINE_RE = /^\[(?:文件|file|附件已保存到本地|附件已保存到电脑|attachment)[:：]\s*(.+?)\]$/i

function basenameFromPath(rawPath: string): string {
  const normalized = rawPath.replace(/\\/g, "/").replace(/\/+$/, "")
  const slash = normalized.lastIndexOf("/")
  return slash >= 0 ? normalized.slice(slash + 1) : normalized
}

export function splitLocalAttachmentsFromPrompt(text: string): {
  files: Array<{ name: string; localPath: string }>
  body: string
} {
  if (!text) return { files: [], body: "" }
  const files: Array<{ name: string; localPath: string }> = []
  const kept: string[] = []
  for (const line of text.split(/\r?\n/)) {
    const match = LOCAL_ATTACHMENT_LINE_RE.exec(line.trim())
    if (match?.[1]) {
      const localPath = match[1].trim()
      if (localPath) {
        files.push({ name: basenameFromPath(localPath) || localPath, localPath })
        continue
      }
    }
    kept.push(line)
  }
  return {
    files,
    body: files.length > 0 ? kept.join("\n").trim() : text,
  }
}

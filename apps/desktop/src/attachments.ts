export type DesktopAttachment = {
  name: string
  mime: string
  data?: string
  localPath?: string
}

const INLINE_IMAGE_MIMES = new Set(["image/png", "image/jpeg", "image/gif", "image/webp"])
const INLINE_IMAGE_MAX_BYTES = 4 * 1024 * 1024
const INLINE_TEXT_MAX_BYTES = 512 * 1024

const TEXT_EXTENSIONS = new Set([".txt", ".md", ".markdown", ".json", ".yaml", ".yml", ".toml", ".xml", ".log", ".csv"])

export function inferAttachmentMime(name: string, browserMime: string): string {
  const trimmed = browserMime.trim()
  if (trimmed) return trimmed
  const lower = name.toLowerCase()
  const dot = lower.lastIndexOf(".")
  const ext = dot >= 0 ? lower.slice(dot) : ""
  if (TEXT_EXTENSIONS.has(ext)) return "text/plain"
  return "application/octet-stream"
}

export function classifyDesktopAttachment(file: {
  name: string
  type: string
  size: number
}): { mode: "inline" | "local_file"; mime: string } {
  const mime = inferAttachmentMime(file.name, file.type)
  if (INLINE_IMAGE_MIMES.has(mime) && file.size <= INLINE_IMAGE_MAX_BYTES) {
    return { mode: "inline", mime }
  }
  if (mime.startsWith("text/") && file.size <= INLINE_TEXT_MAX_BYTES) {
    return { mode: "inline", mime }
  }
  return { mode: "local_file", mime }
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

const LOCAL_ATTACHMENT_LINE_RE =
  /^\[(?:文件|file|附件已保存到本地|附件已保存到电脑|attachment)[:：]\s*(.+?)\]$/i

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

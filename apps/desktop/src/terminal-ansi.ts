/**
 * Lightweight ANSI / control-sequence normalizer and bounded buffer for the
 * MiaoDesktop interactive PTY drawer.
 */

export const MAX_TERMINAL_BUFFER_CHARS = 64_000

const OSC_PATTERN = /\u001b\][^\u0007\u001b]*(?:\u0007|\u001b\\)/g
const CSI_PATTERN = /\u001b\[[0-?]*[ -/]*[@-~]/g
const ESC_SINGLE_PATTERN = /\u001b[@-Z\\-_]/g

export function cleanTerminalChunk(raw: string): string {
  return raw
    .replace(OSC_PATTERN, "")
    .replace(CSI_PATTERN, "")
    .replace(ESC_SINGLE_PATTERN, "")
    .replace(/\r\n/g, "\n")
}

export function appendTerminalOutput(previous: string, chunk: string, limit = MAX_TERMINAL_BUFFER_CHARS): string {
  if (!chunk) return previous
  const cleaned = cleanTerminalChunk(chunk)
  const combined = `${previous}${cleaned}`
  const lines = combined.split("\n").map((line) => {
    if (!line.includes("\r") && !line.includes("\b")) return line
    // Collapse carriage-return progress overwrites (\r) to the latest segment.
    const latest = line.includes("\r") ? line.slice(line.lastIndexOf("\r") + 1) : line
    if (!latest.includes("\b")) return latest
    const chars: string[] = []
    for (const ch of latest) {
      if (ch === "\b") chars.pop()
      else chars.push(ch)
    }
    return chars.join("")
  })
  const merged = lines.join("\n")
  if (merged.length <= limit) return merged
  return merged.slice(merged.length - limit)
}

export function tailTerminalLines(buffer: string, maxLines = 40): string {
  const trimmed = buffer.trimEnd()
  if (!trimmed) return ""
  const lines = trimmed.split("\n")
  return lines.slice(-Math.max(1, maxLines)).join("\n")
}

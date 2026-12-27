/**
 * Composer & long-session ergonomics (Sprint 4):
 * 1. Large-paste (>32 KiB UTF-8) automatic conversion into managed Blob text attachments
 *    with one-click toggle back to inline text.
 * 2. Bounded in-thread timeline search (`Ctrl+F`) capped at 200 matches so long sessions stay instant.
 * 3. Local-first voice dictation using the OS/WebView speech engine (zero third-party cloud uploads).
 */

import type { TimelineItem } from "./events"

export const LARGE_PASTE_THRESHOLD_BYTES = 32 * 1024
export const MAX_TIMELINE_SEARCH_MATCHES = 200

export function utf8ByteLength(text: string): number {
  return new TextEncoder().encode(text).byteLength
}

export function shouldConvertPasteToBlob(text: string, thresholdBytes = LARGE_PASTE_THRESHOLD_BYTES): boolean {
  if (!text) return false
  return utf8ByteLength(text) > thresholdBytes
}

/** Chunked UTF-8 -> base64 encoder safe for multi-megabyte pastes (avoids `String.fromCharCode` stack limits). */
export function utf8ToBase64(text: string): string {
  const bytes = new TextEncoder().encode(text)
  const chunkSize = 0x8000
  const chunks: string[] = []
  for (let offset = 0; offset < bytes.length; offset += chunkSize) {
    const slice = bytes.subarray(offset, offset + chunkSize)
    chunks.push(String.fromCharCode(...slice))
  }
  return btoa(chunks.join(""))
}

export type LargePasteSpec = {
  name: string
  mime: string
  size: number
  lines: number
  dataBase64: string
  inlineText: string
}

export function buildLargePasteSpec(text: string, sequence = 1): LargePasteSpec {
  const size = utf8ByteLength(text)
  const lines = text.split(/\r?\n/).length
  return {
    name: `pasted-text-${sequence}.txt`,
    mime: "text/plain",
    size,
    lines,
    dataBase64: utf8ToBase64(text),
    inlineText: text,
  }
}

export function formatByteSize(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`
}

export type TimelineSearchMatch = {
  timelineIndex: number
  kind: TimelineItem["kind"]
  snippet: string
}

function timelineItemSearchText(item: TimelineItem): string {
  switch (item.kind) {
    case "user":
    case "assistant":
    case "thinking":
      return item.text
    case "failure":
      return item.reason
    case "toolGroup":
      return item.calls
        .map((call) => [call.tool, call.resource, call.output ?? ""].join(" "))
        .join("\n")
  }
}

/** Case-insensitive bounded search across a Session's timeline items. */
export function findTimelineMatches(
  timeline: ReadonlyArray<TimelineItem>,
  rawQuery: string,
  maxMatches = MAX_TIMELINE_SEARCH_MATCHES,
): TimelineSearchMatch[] {
  const query = rawQuery.trim().toLowerCase()
  if (!query) return []
  const matches: TimelineSearchMatch[] = []
  for (let idx = 0; idx < timeline.length; idx += 1) {
    const item = timeline[idx]
    const haystack = timelineItemSearchText(item)
    if (!haystack) continue
    const pos = haystack.toLowerCase().indexOf(query)
    if (pos < 0) continue
    const start = Math.max(0, pos - 24)
    const end = Math.min(haystack.length, pos + query.length + 40)
    const snippet = haystack.slice(start, end).replace(/\s+/g, " ").trim()
    matches.push({ timelineIndex: idx, kind: item.kind, snippet })
    if (matches.length >= maxMatches) break
  }
  return matches
}

type SpeechRecognitionResultLike = {
  isFinal: boolean
  0?: { transcript?: string }
}

type SpeechRecognitionEventLike = {
  resultIndex: number
  results: ArrayLike<SpeechRecognitionResultLike>
}

type SpeechRecognitionInstance = {
  lang: string
  interimResults: boolean
  continuous: boolean
  onresult: ((event: SpeechRecognitionEventLike) => void) | null
  onerror: ((event: { error?: string }) => void) | null
  onend: (() => void) | null
  start: () => void
  stop: () => void
}

type SpeechRecognitionCtor = new () => SpeechRecognitionInstance

function resolveSpeechRecognitionCtor(): SpeechRecognitionCtor | undefined {
  if (typeof window === "undefined") return undefined
  const win = window as unknown as {
    SpeechRecognition?: SpeechRecognitionCtor
    webkitSpeechRecognition?: SpeechRecognitionCtor
  }
  return win.SpeechRecognition ?? win.webkitSpeechRecognition
}

export function isLocalVoiceSupported(): boolean {
  return Boolean(resolveSpeechRecognitionCtor())
}

export type LocalVoiceController = {
  start: () => boolean
  stop: () => void
}

export function createLocalVoiceController(options: {
  lang: string
  onInterim: (text: string) => void
  onFinal: (text: string) => void
  onStateChange: (listening: boolean) => void
  onError: (message: string) => void
}): LocalVoiceController {
  let instance: SpeechRecognitionInstance | undefined

  const stop = () => {
    if (!instance) return
    const current = instance
    instance = undefined
    try {
      current.stop()
    } catch {
      // Ignore already-stopped recognizer.
    }
    options.onInterim("")
    options.onStateChange(false)
  }

  const start = () => {
    const Ctor = resolveSpeechRecognitionCtor()
    if (!Ctor) {
      options.onError("Local speech recognition is not available in this WebView")
      return false
    }
    stop()
    const rec = new Ctor()
    rec.lang = options.lang
    rec.interimResults = true
    rec.continuous = false
    rec.onresult = (event) => {
      let interim = ""
      let finalized = ""
      for (let i = event.resultIndex; i < event.results.length; i += 1) {
        const result = event.results[i]
        const text = result[0]?.transcript ?? ""
        if (result.isFinal) finalized += text
        else interim += text
      }
      options.onInterim(interim.trim())
      if (finalized.trim()) {
        options.onFinal(finalized.trim())
      }
    }
    rec.onerror = (event) => {
      const code = event.error ?? "unknown"
      if (code !== "aborted" && code !== "no-speech") {
        options.onError(`Voice input error: ${code}`)
      }
      options.onInterim("")
      options.onStateChange(false)
      instance = undefined
    }
    rec.onend = () => {
      options.onInterim("")
      options.onStateChange(false)
      instance = undefined
    }
    instance = rec
    try {
      rec.start()
      options.onStateChange(true)
      return true
    } catch (cause) {
      instance = undefined
      options.onStateChange(false)
      options.onError(cause instanceof Error ? cause.message : String(cause))
      return false
    }
  }

  return { start, stop }
}

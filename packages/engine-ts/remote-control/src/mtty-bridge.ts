export * as MttyBridge from "./mtty-bridge"

import { existsSync } from "node:fs"
import { readFile } from "node:fs/promises"
import os from "node:os"
import path from "node:path"

export const PROJECT_ID = "mtty"
export const PROJECT_NAME = "mtty 终端"
export const PREFIX = "mtty:"

const MAX_SCREEN_BYTES = 24 * 1024
const MAX_SCREEN_LINES = 220

export type Pane = {
  readonly sessionID: string
  readonly paneID: string
  readonly title: string
}

export type Screen = {
  readonly text: string
  readonly truncated: boolean
}

export type Client = {
  readonly listPanes: () => Promise<Pane[]>
  readonly readScreen: (paneID: string) => Promise<Screen>
  readonly sendPrompt: (paneID: string, text: string) => Promise<void>
  readonly interrupt: (paneID: string) => Promise<void>
}

export function isSessionID(sessionID: string | undefined): sessionID is string {
  return typeof sessionID === "string" && sessionID.startsWith(PREFIX) && sessionID.length > PREFIX.length
}

export function paneIDFromSession(sessionID: string): string {
  return sessionID.slice(PREFIX.length)
}

export function formatPaneTitle(rawTitle: string, paneID: string): string {
  const trimmed = rawTitle.trim()
  if (!trimmed) return `[终端] ${paneID}`
  const dash = trimmed.match(/^(?:.+?[\\/])?(?:cmd\.exe|powershell\.exe|pwsh\.exe|bash|zsh|fish|sh)\s+-\s+(.+)$/i)
  if (dash?.[1]) return `[终端] ${dash[1].replace(/\s+/g, " ").trim()}`
  const base = trimmed.replace(/^.+[\\/]/, "").trim()
  return `[终端] ${base || paneID}`
}

export function stripAnsi(input: string): string {
  return input
    .replace(/\x1b\][^\x07\x1b]*(?:\x07|\x1b\\)/g, "")
    .replace(/\x1b\[[0-?]*[ -/]*[@-~]/g, "")
    .replace(/\x1b[@-Z\\-_]/g, "")
    .replace(/\r/g, "")
}

export function trimScreen(raw: string): Screen {
  const cleaned = stripAnsi(raw)
    .split("\n")
    .map((line) => line.replace(/\s+$/, ""))
    .filter((line, index, all) => line.length > 0 || (index > 0 && all[index - 1]!.length > 0))
  const sliced = cleaned.length > MAX_SCREEN_LINES ? cleaned.slice(-MAX_SCREEN_LINES) : cleaned
  const joined = sliced.join("\n").trim()
  if (Buffer.byteLength(joined, "utf8") <= MAX_SCREEN_BYTES) {
    return { text: joined, truncated: cleaned.length > MAX_SCREEN_LINES }
  }
  const bytes = Buffer.from(joined, "utf8")
  const tail = bytes.subarray(bytes.length - MAX_SCREEN_BYTES).toString("utf8")
  const firstNewline = tail.indexOf("\n")
  return {
    text: firstNewline >= 0 ? tail.slice(firstNewline + 1) : tail,
    truncated: true,
  }
}

export function make(options: { cli?: string; scrollbackDir?: string } = {}): Client {
  const cli = options.cli ?? resolveCli()
  const scrollback = options.scrollbackDir ?? defaultScrollbackDir()
  return {
    listPanes: async () => {
      if (!cli) return []
      const output = await runCli(cli, ["pane", "list"], 1500)
      if (!output) return []
      const parsed = parseJson(output)
      const list = parsed && Array.isArray(parsed.panes) ? parsed.panes : []
      return list
        .filter((entry): entry is Record<string, unknown> => typeof entry === "object" && entry !== null)
        .filter((entry) => entry.kind === "terminal" && typeof entry.id === "string" && entry.id.length > 0)
        .map((entry) => {
          const paneID = String(entry.id)
          const title = formatPaneTitle(typeof entry.title === "string" ? entry.title : "", paneID)
          return { sessionID: `${PREFIX}${paneID}`, paneID, title }
        })
    },
    readScreen: async (paneID: string) => {
      if (cli) {
        const live = await runCli(cli, ["pane", "screen", "--pane", paneID], 1500)
        const parsed = live ? parseJson(live) : undefined
        if (parsed && typeof parsed.text === "string" && parsed.text.length > 0) {
          return trimScreen(parsed.text)
        }
      }
      if (!scrollback) return { text: "", truncated: false }
      const file = path.join(scrollback, `${paneID}.ansi`)
      const raw = await readFile(file, "utf8").catch(() => "")
      if (!raw) return { text: "", truncated: false }
      return trimScreen(raw)
    },
    sendPrompt: async (paneID: string, text: string) => {
      if (!cli) throw new Error("mtty-cli unavailable")
      const sent = await runCli(cli, ["pane", "send", "--pane", paneID, "--data", text], 3000)
      if (sent === undefined) throw new Error("mtty-cli pane send failed")
      await new Promise((resolve) => setTimeout(resolve, 60))
      const submitted = await runCli(cli, ["pane", "send", "--pane", paneID, "--data", "\r"], 3000)
      if (submitted === undefined) throw new Error("mtty-cli pane submit failed")
    },
    interrupt: async (paneID: string) => {
      if (!cli) throw new Error("mtty-cli unavailable")
      const sent = await runCli(cli, ["pane", "send", "--pane", paneID, "--data", "\x03"], 3000)
      if (sent === undefined) throw new Error("mtty-cli pane interrupt failed")
    },
  }
}

function resolveCli(): string | undefined {
  const explicit = process.env.MTTY_CLI_BIN?.trim()
  if (explicit && existsSync(explicit)) return explicit
  const fromPath = Bun.which("mtty-cli")
  if (fromPath) return fromPath
  if (process.platform === "win32") {
    const candidates = [
      "C:\\Program Files\\mtty\\bin\\mtty-cli.exe",
      process.env.LOCALAPPDATA ? path.join(process.env.LOCALAPPDATA, "mtty", "bin", "mtty-cli.exe") : "",
    ].filter(Boolean)
    return candidates.find((candidate) => existsSync(candidate))
  }
  if (process.platform === "darwin") {
    const app = "/Applications/mtty.app/Contents/MacOS/mtty-cli"
    if (existsSync(app)) return app
  }
  return undefined
}

function defaultScrollbackDir(): string | undefined {
  if (process.platform === "win32") {
    const local = process.env.LOCALAPPDATA?.trim()
    return local ? path.join(local, "mtty", "scrollback") : undefined
  }
  if (process.platform === "darwin") {
    return path.join(os.homedir(), "Library", "Application Support", "mtty", "scrollback")
  }
  const xdg = process.env.XDG_DATA_HOME?.trim()
  if (xdg) return path.join(xdg, "mtty", "scrollback")
  return path.join(os.homedir(), ".local", "share", "mtty", "scrollback")
}

async function runCli(cli: string, args: string[], timeoutMs: number): Promise<string | undefined> {
  const proc = Bun.spawn([cli, ...args], {
    stdout: "pipe",
    stderr: "ignore",
    stdin: "ignore",
  })
  const timer = setTimeout(() => {
    proc.kill()
  }, timeoutMs)
  try {
    const [text, code] = await Promise.all([new Response(proc.stdout).text(), proc.exited])
    return code === 0 ? text : undefined
  } catch {
    return undefined
  } finally {
    clearTimeout(timer)
  }
}

function parseJson(text: string): Record<string, unknown> | undefined {
  try {
    const value: unknown = JSON.parse(text)
    return typeof value === "object" && value !== null && !Array.isArray(value)
      ? (value as Record<string, unknown>)
      : undefined
  } catch {
    return undefined
  }
}

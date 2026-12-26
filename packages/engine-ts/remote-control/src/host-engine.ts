export * as ControlHostEngine from "./host-engine"

import { createHash, randomBytes, timingSafeEqual } from "node:crypto"
import { type FileHandle, mkdir, open, readdir, readFile, realpath, stat, unlink, writeFile } from "node:fs/promises"
import os from "node:os"
import path from "node:path"
import { ControlAgent } from "./agent"
import { ControlHost } from "./host"
import { MttyBridge } from "./mtty-bridge"
import { ControlProjection } from "./projection"
import {
  buildMiaoUsageInspection,
  normalizeCommandName,
  parseTerminalCommandOutput,
} from "./usage-parser"

/** The slice of the engine HTTP attachment this adapter needs. */
export type Engine = {
  readonly request: (method: string, params: unknown) => Promise<unknown>
  readonly command: (method: string) => Promise<unknown>
  readonly admit: (
    input: { session_id: string; input_id: string; prompt: string; delivery?: "steer" | "queue" },
    resume?: boolean,
    attachments?: ReadonlyArray<unknown>,
  ) => Promise<unknown>
}

export type Options = {
  readonly commands?: ReadonlyArray<string | ControlHost.Command>
  readonly maxAttachmentBytes?: number
  readonly maxPromptCharacters?: number
  readonly waitMsCeiling?: number
  readonly sleep?: (ms: number) => Promise<void>
  /** Local publication gate: unpublished Sessions never appear in a listing. */
  readonly visible?: (sessionID: string) => boolean
  /** Optional bridge exposing live mtty terminal tabs as remote sessions. */
  readonly mtty?: MttyBridge.Client
  /** When true (MiaoDesktop host), expose non-archived top-level Desktop sessions as active. */
  readonly desktopMode?: boolean
  /** Runtime identity used as the live projection epoch for mtty terminal panes. */
  readonly runtimeID?: string
  /** Directory where chunked remote file uploads (up to 2 GB) are stored. */
  readonly uploadDir?: string
  /** Callback invoked when `session.create` creates a new engine session. */
  readonly onSessionCreated?: (sessionID: string, projectID: string) => void
  /** Disable the direct LAN HTTP upload listener (useful in isolated tests). */
  readonly disableDirectUpload?: boolean
  /** Override advertised direct-upload host (useful in loopback tests). */
  readonly directUploadHost?: string
}

const DEFAULT_WAIT_MS_CEILING = 2_000
const MAX_PAGE_BYTES = 48 * 1024
const MAX_EVENT_TEXT_CHARS = 32_000
const MAX_UPLOAD_BYTES = 2 * 1024 * 1024 * 1024
const MAX_UPLOAD_CHUNK_BYTES = 256 * 1024
// SecureChannel caps each sealed plaintext frame at 128 KiB. A 92 KiB raw chunk
// base64-encodes to ~122.7 KiB, leaving ~5.3 KiB headroom for the JSON envelope.
const ADVERTISED_UPLOAD_CHUNK_BYTES = 92 * 1024
const STAT_INLINE_DOWNLOAD_BYTES = 32 * 1024
const INIT_INLINE_DOWNLOAD_BYTES = 64 * 1024
const DIRECT_TICKET_TTL_MS = 30 * 60_000
const OPEN_UPLOAD_IDLE_MS = 60_000

type Row = Record<string, unknown>

const MTTY_INTERRUPT_COOLDOWN_MS = 3_000
const MTTY_SUBMIT_GRACE_MS = 60_000
const MTTY_AWAITING_REPLY_MS = 5 * 60_000
const MTTY_SCREEN_SUBMIT_GRACE_MS = 15_000

type MttyLiveRecord = {
  readonly id: string
  readonly step: number
  readonly startBaseSeq: number
  readonly startedAt: number
  readonly endBaseSeq?: number
  readonly endedAt?: number
}

type MttyPaneState = {
  revision: number
  text: string
  activity: string
  activityStep?: number
  liveStep?: number
  turnSeqByKey: Map<string, number>
  liveRecords: MttyLiveRecord[]
  nextSeqBase: number
  pendingQuestionID?: string
  interruptedStep?: number
  interruptedAt?: number
  lastAssistantStep?: number
  submittedAt?: number
  submittedAssistantStep?: number
  submittedScreenText?: string
  updatedAt: number
}

const stopHandles = new WeakMap<object, () => Promise<void>>()

export async function stop(methods: object): Promise<void> {
  await stopHandles.get(methods)?.()
}

export function methods(engine: Engine, options: Options = {}) {
  const mttyState = new Map<string, MttyPaneState>()
  const createdSessions = new Map<string, { projectID: string; createdAt: number }>()
  const sessionWorkspaceCache = new Map<string, string>()
  let lastValidModelBinding: { protocol: string; model: string; route_id?: string; variant?: string } | undefined
  const mttyEpoch = options.runtimeID ?? "mtty-terminal"
  const uploadsRoot = options.uploadDir ?? path.join(os.homedir(), ".local", "share", "miao", "uploads")

  const extractValidModelBinding = (
    snap: Row | undefined,
  ): { protocol: string; model: string; route_id?: string; variant?: string } | undefined => {
    const raw = record(snap?.model_selection) ?? record(snap?.model_binding)
    const protocol = text(raw?.protocol)?.trim()
    const model = text(raw?.model)?.trim()
    if (!protocol || !model || model === "model" || model === "unavailable/model") return undefined
    const routeID = text(raw?.route_id)?.trim()
    const variant = text(raw?.variant)?.trim()
    return {
      protocol,
      model,
      ...(routeID ? { route_id: routeID } : {}),
      ...(variant ? { variant } : {}),
    }
  }

  const ensureSessionModelSelected = async (sessionID: string): Promise<void> => {
    const snap = record(
      await engine.request("snapshot", { session_id: sessionID, metadata_only: true }).catch(() => undefined),
    )
    const current = extractValidModelBinding(snap)
    if (current) {
      lastValidModelBinding = current
      return
    }
    let binding = lastValidModelBinding
    if (!binding) {
      const rows = catalog(await engine.command("session_catalog").catch(() => []))
      const recent = [...rows]
        .sort((a, b) => (number(b.updated_at_ms) ?? 0) - (number(a.updated_at_ms) ?? 0))
        .slice(0, 6)
      for (const row of recent) {
        const sid = text(row.session_id)
        if (!sid || sid === sessionID) continue
        const otherSnap = record(
          await engine.request("snapshot", { session_id: sid, metadata_only: true }).catch(() => undefined),
        )
        const found = extractValidModelBinding(otherSnap)
        if (found) {
          binding = found
          break
        }
      }
    }
    if (!binding) {
      const entries = parseModelCatalog(await engine.command("model_catalog").catch(() => []))
      const first = entries.find((entry) => entry.protocol && entry.model && entry.model !== "unavailable/model")
      if (first) {
        binding = {
          protocol: first.protocol,
          model: first.model,
          ...(first.routeID ? { route_id: first.routeID } : {}),
        }
      }
    }
    if (!binding) return
    await engine.request("select_model", { session_id: sessionID, binding }).catch(() => {})
    lastValidModelBinding = binding
  }

  const resolveSessionWorkspace = async (sessionID: string, snapshot: Row): Promise<string | undefined> => {
    const direct = text(snapshot.location) ?? text(snapshot.workspace) ?? text(snapshot.cwd)
    if (direct && direct !== "default" && direct !== MttyBridge.PROJECT_ID) {
      sessionWorkspaceCache.set(sessionID, direct)
      return direct
    }
    const created = createdSessions.get(sessionID)?.projectID
    if (created && created !== "default" && created !== MttyBridge.PROJECT_ID) {
      sessionWorkspaceCache.set(sessionID, created)
      return created
    }
    const cached = sessionWorkspaceCache.get(sessionID)
    if (cached) return cached
    const rows = catalog(await engine.command("session_catalog").catch(() => []))
    for (const row of rows) {
      const sid = text(row.session_id)
      const loc = text(row.location)
      if (sid && loc && loc !== "default" && loc !== MttyBridge.PROJECT_ID) {
        sessionWorkspaceCache.set(sid, loc)
      }
    }
    return sessionWorkspaceCache.get(sessionID)
  }
  const host = ControlHost.methods({
    commands: options.commands,
    maxAttachmentBytes: options.maxAttachmentBytes,
    maxPromptCharacters: options.maxPromptCharacters,
    admit: (admission, request) =>
      guard(true, async () => {
        const inputID = ControlHost.inputID(request.operationID!)
        if (options.mtty && MttyBridge.isSessionID(request.sessionID)) {
          const paneID = MttyBridge.paneIDFromSession(request.sessionID)
          const savedNotes: string[] = []
          if (admission.attachments.length > 0) {
            const dir = path.join(uploadsRoot, sanitizeUploadName(inputID))
            await mkdir(dir, { recursive: true })
            for (let index = 0; index < admission.attachments.length; index += 1) {
              const attachment = admission.attachments[index]!
              const fallbackExt = attachment.mime.split("/")[1]?.replace(/[^a-zA-Z0-9]/g, "") || "bin"
              const rawName = attachment.metadata?.name || `attachment-${index + 1}.${fallbackExt}`
              const safeName = sanitizeUploadName(rawName)
              const destination = path.join(dir, `${index + 1}-${safeName}`)
              await writeFile(destination, Buffer.from(attachment.data, "base64"))
              savedNotes.push(`[附件已保存到电脑: ${destination}]`)
            }
          }
          const promptText = [admission.text.trim(), ...savedNotes].filter(Boolean).join("\n")
          if (admission.delivery === "immediate") {
            if (options.mtty.sendImmediate) {
              await options.mtty.sendImmediate(paneID, promptText)
            } else if (promptText) {
              await options.mtty.sendPrompt(paneID, promptText)
            }
          } else {
            await options.mtty.sendPrompt(paneID, promptText)
          }
          const prev = mttyState.get(paneID)
          const now = Date.now()
          const openedQuestions =
            promptText.startsWith("/") && options.mtty.listQuestions
              ? await options.mtty.listQuestions(paneID).catch(() => [])
              : []
          const hasSubmission =
            openedQuestions.length === 0 && (Boolean(promptText) || admission.delivery === "immediate")
          mttyState.set(paneID, {
            revision: (prev?.revision ?? 0) + 1,
            text: prev?.text ?? "",
            activity: hasSubmission ? (prev?.activity || "已收到，正在处理…") : "",
            activityStep: prev?.activityStep,
            liveStep: prev?.liveStep,
            turnSeqByKey: prev?.turnSeqByKey ?? new Map(),
            liveRecords: prev?.liveRecords ?? [],
            nextSeqBase: prev?.nextSeqBase ?? 10,
            pendingQuestionID: openedQuestions[0]?.id ?? prev?.pendingQuestionID,
            interruptedStep: undefined,
            interruptedAt: undefined,
            lastAssistantStep: prev?.lastAssistantStep,
            submittedAt: hasSubmission ? now : undefined,
            submittedAssistantStep: hasSubmission ? (prev?.lastAssistantStep ?? -1) : prev?.submittedAssistantStep,
            submittedScreenText: hasSubmission ? prev?.text : prev?.submittedScreenText,
            updatedAt: now,
          })
          return {
            status: "accepted",
            messageID: inputID,
            sessionID: request.sessionID,
          }
        }
        if (admission.delivery === "immediate" && !admission.text.trim() && admission.attachments.length === 0) {
          return {
            status: "accepted",
            messageID: inputID,
            sessionID: request.sessionID,
          }
        }
        await ensureSessionModelSelected(request.sessionID!)
        const result = record(
          await engine.admit(
            {
              session_id: request.sessionID!,
              input_id: inputID,
              prompt: admission.text,
              delivery: admission.delivery === "queue" ? "queue" : "steer",
            },
            true,
            admission.attachments,
          ),
        )
        const admittedSeq = number(result?.admitted_seq)
        return {
          status: "accepted",
          messageID: inputID,
          sessionID: request.sessionID,
          ...(admittedSeq === undefined ? {} : { admittedSeq }),
        }
      }),
  })
  const openUploads = new Map<
    string,
    { handle: FileHandle; destination: string; safeName: string; timer: ReturnType<typeof setTimeout> }
  >()
  const directTickets = new Map<
    string,
    {
      token: Buffer
      dir: string
      destination: string
      safeName: string
      totalBytes: number
      expiresAt: number
      inFlight?: boolean
    }
  >()
  const directDownloads = new Map<
    string,
    {
      token: Buffer
      filePath: string
      safeName: string
      mimeType: string
      size: number
      expiresAt: number
    }
  >()
  let directServer: ReturnType<typeof Bun.serve> | undefined

  function sweepDirectTickets() {
    const now = Date.now()
    for (const [id, ticket] of directTickets) {
      if (ticket.expiresAt <= now) directTickets.delete(id)
    }
    for (const [id, ticket] of directDownloads) {
      if (ticket.expiresAt <= now) directDownloads.delete(id)
    }
  }

  function ensureDirectServer(): number | undefined {
    if (options.disableDirectUpload) return undefined
    if (directServer) return directServer.port
    try {
      directServer = Bun.serve({
        hostname: "0.0.0.0",
        port: 0,
        maxRequestBodySize: MAX_UPLOAD_BYTES,
        idleTimeout: 255,
        async fetch(req) {
          const url = new URL(req.url)
          if (req.method === "GET" && url.pathname === "/health") {
            return new Response("ok", { status: 200, headers: { "cache-control": "no-store" } })
          }
          if (req.method === "GET" && url.pathname.startsWith("/download/")) {
            sweepDirectTickets()
            const id = url.pathname.slice("/download/".length)
            const ticket = directDownloads.get(id)
            if (!ticket) return new Response("Not found", { status: 404 })
            const auth = req.headers.get("authorization") ?? ""
            const supplied = auth.startsWith("Bearer ") ? Buffer.from(auth.slice(7).trim(), "utf8") : Buffer.alloc(0)
            if (supplied.byteLength !== ticket.token.byteLength || !timingSafeEqual(supplied, ticket.token)) {
              return new Response("Unauthorized", { status: 401 })
            }
            return new Response(Bun.file(ticket.filePath), {
              status: 200,
              headers: {
                "content-type": ticket.mimeType,
                "content-length": String(ticket.size),
                "content-disposition": `attachment; filename*=UTF-8''${encodeURIComponent(ticket.safeName)}`,
                "cache-control": "no-store",
              },
            })
          }
          if (req.method === "PUT" && url.pathname.startsWith("/upload/")) {
            sweepDirectTickets()
            const id = url.pathname.slice("/upload/".length)
            const ticket = directTickets.get(id)
            if (!ticket) return new Response("Not found", { status: 404 })
            const auth = req.headers.get("authorization") ?? ""
            const supplied = auth.startsWith("Bearer ") ? Buffer.from(auth.slice(7).trim(), "utf8") : Buffer.alloc(0)
            if (supplied.byteLength !== ticket.token.byteLength || !timingSafeEqual(supplied, ticket.token)) {
              return new Response("Unauthorized", { status: 401 })
            }
            if (ticket.inFlight) return new Response("Upload already in progress", { status: 409 })
            if (!req.body) return new Response("Empty body", { status: 400 })
            ticket.inFlight = true
            let completed = false
            let handle: FileHandle | undefined
            let written = 0
            const maxAllowed =
              ticket.totalBytes > 0 ? Math.min(ticket.totalBytes, MAX_UPLOAD_BYTES) : MAX_UPLOAD_BYTES
            try {
              await mkdir(ticket.dir, { recursive: true })
              handle = await open(ticket.destination, "w")
              const reader = req.body.getReader()
              while (true) {
                const next = await reader.read()
                if (next.done) break
                const chunk = next.value
                if (!chunk || chunk.byteLength === 0) continue
                written += chunk.byteLength
                if (written > maxAllowed) {
                  await reader.cancel()
                  directTickets.delete(id)
                  return new Response("Payload too large", { status: 413 })
                }
                await handle.write(chunk, 0, chunk.byteLength)
              }
              completed = true
            } finally {
              await handle?.close().catch(() => {})
              if (completed) {
                directTickets.delete(id)
              } else {
                await unlink(ticket.destination).catch(() => {})
                ticket.inFlight = false
              }
            }
            return Response.json({
              ok: true,
              uploadID: id,
              path: ticket.destination,
              name: ticket.safeName,
              bytes: written,
            })
          }
          return new Response("Not found", { status: 404 })
        },
      })
      directServer.unref()
      return directServer.port
    } catch {
      return undefined
    }
  }

  async function closeOpenUpload(uploadID: string) {
    const entry = openUploads.get(uploadID)
    if (!entry) return
    openUploads.delete(uploadID)
    clearTimeout(entry.timer)
    await entry.handle.close().catch(() => {})
  }

  async function stopDirectResources() {
    for (const id of [...openUploads.keys()]) {
      await closeOpenUpload(id)
    }
    directTickets.clear()
    directDownloads.clear()
    directServer?.stop(true)
    directServer = undefined
  }

  const result = {
    ...host,
    capabilities: async (request: ControlAgent.Request, context: ControlAgent.Context) => {
      const base = (
        host.capabilities
          ? await host.capabilities(request, context)
          : ControlHost.capabilities({
              commands: options.commands,
              maxAttachmentBytes: options.maxAttachmentBytes,
              maxPromptCharacters: options.maxPromptCharacters,
            })
      ) as Record<string, unknown>
      return {
        ...base,
        maxUploadBytes: MAX_UPLOAD_BYTES,
        maxUploadChunkBytes: ADVERTISED_UPLOAD_CHUNK_BYTES,
        directUpload: !options.disableDirectUpload,
        sessionCommands: true,
        immediateSend: true,
        terminalCreate: Boolean(options.mtty?.createPane),
        terminalClose: Boolean(options.mtty?.closePane),
        fsBrowse: true,
        fsDownload: true,
      }
    },
    "fs.list": (request: ControlAgent.Request, context: ControlAgent.Context) =>
      guard(false, async () => {
        const payload = record(request.payload) ?? {}
        const rawPath = text(payload.path)?.trim() ?? ""
        if (!rawPath) {
          const entries = await listRootEntries()
          return {
            status: "completed",
            path: "",
            name: os.hostname() || "电脑",
            parent: "",
            isRoot: true,
            entries,
          }
        }
        const resolved = resolveBrowsePath(rawPath)
        await assertPathAllowedForGrant(resolved, context.grant, false)
        const dirEntries = await readdir(resolved, { withFileTypes: true }).catch((error) => {
          const code = record(error)?.code
          if (code === "EACCES" || code === "EPERM") {
            throw new ControlAgent.RequestError("forbidden")
          }
          throw new ControlAgent.RequestError("not_found")
        })
        const resolvedFolders = (
          await Promise.all(
            dirEntries.map(async (entry) => {
              if (shouldSkipFolder(entry.name)) return undefined
              if (entry.isDirectory()) return entry.name
              if (entry.isSymbolicLink()) {
                const info = await stat(path.join(resolved, entry.name)).catch(() => undefined)
                if (info?.isDirectory()) return entry.name
              }
              return undefined
            }),
          )
        )
          .filter((name): name is string => name !== undefined)
          .sort(compareFolderNames)
          .slice(0, 300)
        const entries = await Promise.all(
          resolvedFolders.map(async (folderName, index) => {
            const fullPath = path.join(resolved, folderName)
            const childCount = index < 80 ? await countVisibleSubfolders(fullPath) : undefined
            return {
              name: folderName,
              path: fullPath,
              kind: "folder" as const,
              ...(childCount !== undefined ? { childCount } : {}),
            }
          }),
        )
        const parentDir = path.dirname(resolved)
        const parent = parentDir === resolved ? "" : parentDir
        const trimmed = resolved.replace(/[\\/]+$/, "")
        const name = trimmed.split(/[\\/]/).filter(Boolean).at(-1) || resolved
        return {
          status: "completed",
          path: resolved,
          name,
          parent,
          isRoot: false,
          entries,
        }
      }),
    "fs.download": (request: ControlAgent.Request, context: ControlAgent.Context) =>
      guard(false, async () => {
        const payload = record(request.payload) ?? {}
        const action = text(payload.action)?.trim() ?? "stat"
        const rawPath = text(payload.path)?.trim() ?? ""
        if (!rawPath) throw new ControlAgent.RequestError("invalid_request")
        const resolved = normalizeDownloadPath(rawPath)
        await assertPathAllowedForGrant(resolved, context.grant, true)
        const fileStat = await stat(resolved).catch(() => undefined)
        const fileName = path.basename(resolved)
        const mimeType = inferMimeType(resolved)

        if (action === "stat") {
          if (!fileStat) {
            return {
              status: "completed",
              exists: false,
              isFile: false,
              path: resolved,
              name: fileName,
              size: 0,
              mimeType,
            }
          }
          const isFile = fileStat.isFile()
          let inlineData: string | undefined
          if (isFile && fileStat.size <= STAT_INLINE_DOWNLOAD_BYTES && payload.inline !== false) {
            const bytes = await readFile(resolved).catch(() => undefined)
            if (bytes && bytes.byteLength <= STAT_INLINE_DOWNLOAD_BYTES) {
              inlineData = bytes.toString("base64")
            }
          }
          return {
            status: "completed",
            exists: true,
            isFile,
            path: resolved,
            name: fileName,
            size: isFile ? fileStat.size : 0,
            mtimeMs: Math.floor(fileStat.mtimeMs),
            mimeType,
            ...(inlineData !== undefined ? { inlineData } : {}),
          }
        }

        if (!fileStat || !fileStat.isFile()) {
          throw new ControlAgent.RequestError("not_found")
        }
        if (fileStat.size > MAX_UPLOAD_BYTES) {
          throw new ControlAgent.RequestError("invalid_request")
        }

        if (action === "init") {
          const downloadID = `dl_${randomBytes(12).toString("hex")}`
          let inlineData: string | undefined
          if (fileStat.size <= INIT_INLINE_DOWNLOAD_BYTES) {
            const bytes = await readFile(resolved).catch(() => undefined)
            if (bytes && bytes.byteLength <= INIT_INLINE_DOWNLOAD_BYTES) {
              inlineData = bytes.toString("base64")
            }
          }
          const port = ensureDirectServer()
          let direct: { urls: string[]; token: string; expiresAt: number } | undefined
          if (port !== undefined) {
            sweepDirectTickets()
            const tokenStr = randomBytes(24).toString("base64url")
            const expiresAt = Date.now() + 5 * 60 * 1000
            const urls = options.directUploadHost
              ? [`http://${options.directUploadHost}:${port}/download/${downloadID}`]
              : selectLanDownloadURLs(os.networkInterfaces(), port, downloadID)
            if (urls.length > 0) {
              directDownloads.set(downloadID, {
                token: Buffer.from(tokenStr, "utf8"),
                filePath: resolved,
                safeName: sanitizeUploadName(fileName),
                mimeType,
                size: fileStat.size,
                expiresAt,
              })
              direct = { urls, token: tokenStr, expiresAt }
            }
          }
          return {
            status: "completed",
            downloadID,
            path: resolved,
            name: fileName,
            size: fileStat.size,
            mtimeMs: Math.floor(fileStat.mtimeMs),
            mimeType,
            chunkBytes: ADVERTISED_UPLOAD_CHUNK_BYTES,
            ...(inlineData !== undefined ? { inlineData } : {}),
            ...(direct ? { direct } : {}),
          }
        }

        if (action === "chunk") {
          const requestedOffset = Math.max(0, Math.floor(number(payload.offset) ?? 0))
          const requestedLength = Math.min(
            Math.max(1, Math.floor(number(payload.length) ?? ADVERTISED_UPLOAD_CHUNK_BYTES)),
            ADVERTISED_UPLOAD_CHUNK_BYTES,
          )
          if (requestedOffset >= fileStat.size) {
            return {
              status: "completed",
              path: resolved,
              name: fileName,
              size: fileStat.size,
              mimeType,
              offset: requestedOffset,
              bytesRead: 0,
              data: "",
              eof: true,
            }
          }
          const toRead = Math.min(requestedLength, fileStat.size - requestedOffset)
          const buf = Buffer.allocUnsafe(toRead)
          const handle = await open(resolved, "r").catch((error) => {
            const code = record(error)?.code
            if (code === "EACCES" || code === "EPERM") {
              throw new ControlAgent.RequestError("forbidden")
            }
            throw new ControlAgent.RequestError("not_found")
          })
          let bytesRead = 0
          try {
            const res = await handle.read(buf, 0, toRead, requestedOffset)
            bytesRead = res.bytesRead
          } finally {
            await handle.close().catch(() => {})
          }
          const slice = bytesRead === toRead ? buf : buf.subarray(0, bytesRead)
          return {
            status: "completed",
            path: resolved,
            name: fileName,
            size: fileStat.size,
            mimeType,
            offset: requestedOffset,
            bytesRead,
            data: slice.toString("base64"),
            eof: requestedOffset + bytesRead >= fileStat.size,
          }
        }

        throw new ControlAgent.RequestError("invalid_request")
      }),
    "session.command": (request: ControlAgent.Request, _context: ControlAgent.Context) =>
      guard(true, async () => {
        if (!request.sessionID) throw new ControlAgent.RequestError("invalid_request")
        const payload = record(request.payload) ?? {}
        const rawCommand = text(payload.command) ?? ""
        const command = normalizeCommandName(rawCommand)
        if (!/^\/[a-z0-9][a-z0-9._:-]{0,63}$/i.test(command)) {
          throw new ControlAgent.RequestError("invalid_request")
        }
        if (options.mtty && MttyBridge.isSessionID(request.sessionID)) {
          const paneID = MttyBridge.paneIDFromSession(request.sessionID)
          if (options.mtty.runCommand) {
            const output = await options.mtty.runCommand(paneID, command)
            return {
              status: "completed",
              ...parseTerminalCommandOutput(command, output.rawText, output.agent),
            }
          }
          await options.mtty.sendPrompt(paneID, command)
          const sleep = options.sleep ?? ((ms: number) => new Promise<void>((resolve) => setTimeout(resolve, ms)))
          await sleep(600)
          const screen = await options.mtty.readScreen(paneID)
          return {
            status: "completed",
            ...parseTerminalCommandOutput(command, screen.text),
          }
        }
        const sleep = options.sleep ?? ((ms: number) => new Promise<void>((resolve) => setTimeout(resolve, ms)))
        let quota = await engine.command("quota").catch(() => undefined)
        if (record(quota)?.pending === true) {
          await sleep(600)
          quota = (await engine.command("quota").catch(() => undefined)) ?? quota
        }
        const [usage, snapshot] = await Promise.all([
          engine.request("usage", { session_id: request.sessionID }).catch(() => undefined),
          engine.request("snapshot", { session_id: request.sessionID, metadata_only: true }).catch(() => undefined),
        ])
        return {
          status: "completed",
          ...buildMiaoUsageInspection(command, quota, usage, snapshot),
        }
      }),
    "session.create": (request: ControlAgent.Request, _context: ControlAgent.Context) =>
      guard(true, async () => {
        const payload = record(request.payload) ?? {}
        const kind = text(payload.kind)?.trim().toLowerCase()
        const rawProjectID = request.projectID?.trim() || ""
        const rawDir = text(payload.directoryID)?.trim() ?? ""
        const normalizedDir = /^[A-Za-z]:$/.test(rawDir) ? `${rawDir}\\` : rawDir
        const targetCwd =
          normalizedDir ||
          (rawProjectID && rawProjectID !== MttyBridge.PROJECT_ID && rawProjectID !== "default"
            ? rawProjectID
            : undefined)
        const wantsTerminal = kind === "terminal" || rawProjectID === MttyBridge.PROJECT_ID
        if (options.mtty?.createPane && (wantsTerminal || kind !== "miao")) {
          const pane = await options.mtty.createPane(targetCwd)
          if (pane) {
            const now = Date.now()
            const folderLabel = targetCwd
              ?.replace(/[\\/]+$/, "")
              .split(/[\\/]/)
              .filter(Boolean)
              .at(-1)
            const displayTitle =
              folderLabel && /^\[终端\]\s*(?:shell\b|pane\d+)/i.test(pane.title)
                ? `[终端] ${folderLabel}`
                : pane.title
            return {
              status: "completed",
              data: {
                id: pane.sessionID,
                title: displayTitle,
                projectID: MttyBridge.PROJECT_ID,
                active: true,
                time: { created: now, updated: now },
              },
            }
          }
        }
        const projectID = targetCwd || (wantsTerminal || options.desktopMode || rawProjectID === "default" ? os.homedir() : "")
        if (!projectID || projectID === MttyBridge.PROJECT_ID) {
          throw new ControlAgent.RequestError("invalid_request")
        }
        const id = `ses_${createHash("sha256").update(request.operationID ?? `${Date.now()}`).digest("hex").slice(0, 24)}`
        const folderLabel = projectID.replace(/[\\/]+$/, "").split(/[\\/]/).filter(Boolean).at(-1)
        const title = text(payload.title)?.trim() || folderLabel || "新会话"
        await engine.request("rename", { session_id: id, title })
        await ensureSessionModelSelected(id)
        const now = Date.now()
        const alreadyCreated = createdSessions.has(id)
        createdSessions.set(id, { projectID, createdAt: now })
        options.onSessionCreated?.(id, projectID)
        if (!alreadyCreated && !wantsTerminal) {
          void options.mtty?.openSession?.(id, projectID).catch(() => {})
        }
        return {
          status: "completed",
          data: {
            id,
            title,
            projectID,
            active: true,
            time: { created: now, updated: now },
          },
        }
      }),
    "session.upload": (request: ControlAgent.Request, _context: ControlAgent.Context) =>
      guard(true, async () => {
        const payload = record(request.payload) ?? {}
        const uploadID = text(payload.uploadID) ?? ""
        const rawName = text(payload.name) ?? ""
        const totalBytes = number(payload.totalBytes)
        if (
          !/^[A-Za-z0-9_-]{8,128}$/.test(uploadID) ||
          totalBytes === undefined ||
          !Number.isSafeInteger(totalBytes) ||
          totalBytes < 1 ||
          totalBytes > MAX_UPLOAD_BYTES
        ) {
          throw new ControlAgent.RequestError("invalid_request")
        }
        const safeName = sanitizeUploadName(rawName)
        const dir = path.join(uploadsRoot, uploadID)
        const destination = path.join(dir, safeName)
        if (text(payload.mode) === "init") {
          sweepDirectTickets()
          const port = ensureDirectServer()
          const urls = port
            ? options.directUploadHost
              ? [`http://${options.directUploadHost}:${port}/upload/${uploadID}`]
              : lanUploadURLs(port, uploadID)
            : []
          const tokenHex = urls.length > 0 ? randomBytes(32).toString("hex") : undefined
          if (tokenHex) {
            directTickets.set(uploadID, {
              token: Buffer.from(tokenHex, "utf8"),
              dir,
              destination,
              safeName,
              totalBytes,
              expiresAt: Date.now() + DIRECT_TICKET_TTL_MS,
            })
          }
          return {
            status: "completed",
            uploadID,
            maxChunkBytes: ADVERTISED_UPLOAD_CHUNK_BYTES,
            ...(tokenHex ? { directURLs: urls, token: tokenHex } : {}),
          }
        }
        const offsetValue = number(payload.offset)
        const data = text(payload.data) ?? ""
        const done = payload.done === true
        if (offsetValue === undefined || !Number.isSafeInteger(offsetValue) || offsetValue < 0) {
          throw new ControlAgent.RequestError("invalid_request")
        }
        const bytes = data.length > 0 ? Buffer.from(data, "base64") : Buffer.alloc(0)
        if (bytes.byteLength > MAX_UPLOAD_CHUNK_BYTES || offsetValue + bytes.byteLength > totalBytes) {
          throw new ControlAgent.RequestError("invalid_request")
        }
        let entry = openUploads.get(uploadID)
        if (!entry) {
          await mkdir(dir, { recursive: true })
          const handle = await open(destination, offsetValue === 0 ? "w" : "r+").catch(() => open(destination, "w"))
          const timer = setTimeout(() => {
            void closeOpenUpload(uploadID)
          }, OPEN_UPLOAD_IDLE_MS)
          entry = { handle, destination, safeName, timer }
          openUploads.set(uploadID, entry)
        } else {
          clearTimeout(entry.timer)
          entry.timer = setTimeout(() => {
            void closeOpenUpload(uploadID)
          }, OPEN_UPLOAD_IDLE_MS)
        }
        if (bytes.byteLength > 0) {
          await entry.handle.write(bytes, 0, bytes.byteLength, offsetValue)
        }
        if (done) {
          await closeOpenUpload(uploadID)
        }
        const received = offsetValue + bytes.byteLength
        return {
          status: "completed",
          uploadID,
          received,
          done,
          ...(done ? { path: destination, name: safeName } : {}),
        }
      }),
    "project.list": (_request: ControlAgent.Request, context: ControlAgent.Context) =>
      guard(false, async () => {
        const rows = catalog(await engine.command("session_catalog"))
        const visible = options.visible ?? (() => true)
        const allowedProjects = context.grant?.projectIDs?.length ? new Set(context.grant.projectIDs) : undefined
        const locations = [
          ...new Set(
            rows
              .filter((row) => visible(String(row.session_id)))
              .map((row) => text(row.location))
              .filter((loc): loc is string => Boolean(loc && (!allowedProjects || allowedProjects.has(loc)))),
          ),
        ]
        const projects: Array<{
          id: string
          name: string
          directories: Array<{ id: string; name: string; path?: string }>
        }> = locations.map((loc) => {
          const normalized = /^[A-Za-z]:$/.test(loc) ? `${loc}\\` : loc
          const trimmed = normalized.replace(/[\\/]+$/, "")
          const name = trimmed.split(/[\\/]/).filter(Boolean).at(-1) || normalized
          return {
            id: loc,
            name,
            directories: [{ id: normalized, name, path: normalized }],
          }
        })
        if (options.mtty && (!allowedProjects || allowedProjects.has(MttyBridge.PROJECT_ID))) {
          const [panes, mttyDirs] = await Promise.all([
            options.mtty.listPanes(),
            options.mtty.listDirectories ? options.mtty.listDirectories().catch(() => []) : Promise.resolve([]),
          ])
          if (panes.length > 0 || mttyDirs.length > 0) {
            projects.unshift({
              id: MttyBridge.PROJECT_ID,
              name: MttyBridge.PROJECT_NAME,
              directories: mttyDirs,
            })
          }
        }
        return { data: projects }
      }),
    "pending.list": (_request: ControlAgent.Request, _context: ControlAgent.Context) =>
      guard(false, async () => ({ data: [] })),
    "provider.list": (_request: ControlAgent.Request, _context: ControlAgent.Context) =>
      guard(false, async () => ({ data: [] })),
    "selection.list": (request: ControlAgent.Request, _context: ControlAgent.Context) =>
      guard(false, async () => {
        if (options.mtty && MttyBridge.isSessionID(request.sessionID)) {
          if (options.mtty.getSelection) {
            return await options.mtty.getSelection(MttyBridge.paneIDFromSession(request.sessionID))
          }
          return {
            agents: [],
            models: [],
            runtime: { id: "terminal", name: "终端 Shell", kind: "terminal" },
          }
        }
        const [entries, snapshot] = await Promise.all([
          engine.command("model_catalog").catch(() => []).then(parseModelCatalog),
          request.sessionID
            ? engine.request("snapshot", { session_id: request.sessionID, metadata_only: true }).catch(() => undefined)
            : Promise.resolve(undefined),
        ])
        const snap = record(snapshot)
        const activeMode = text(snap?.mode)?.trim()
        const binding = record(snap?.model_selection) ?? record(snap?.model_binding) ?? record(snap?.model)
        const validBinding = extractValidModelBinding(snap)
        if (validBinding) lastValidModelBinding = validBinding
        const activeModelRaw =
          text(binding?.route_id)?.trim() ??
          text(binding?.model)?.trim() ??
          text(snap?.model)?.trim()
        const activeVariant = text(binding?.variant)?.trim()
        const matched = activeModelRaw
          ? entries.find((entry) => entry.id === activeModelRaw || entry.model === activeModelRaw || entry.routeID === activeModelRaw)
          : undefined
        const current =
          activeMode || matched || activeModelRaw
            ? {
                ...(activeMode ? { agent: activeMode } : {}),
                ...(matched ? { modelID: matched.id, modelName: matched.name, providerID: matched.providerID } : {}),
                ...(!matched && activeModelRaw ? { modelName: activeModelRaw } : {}),
                ...(activeVariant ? { variant: activeVariant } : {}),
              }
            : undefined
        return {
          agents: [{ id: "build" }, { id: "plan" }],
          models: entries.slice(0, 4096).map(({ id, providerID, name, variants }) => ({
            id,
            providerID,
            name,
            variants,
          })),
          runtime: {
            id: "miao",
            name: "miao",
            kind: "miao",
            modeLabel: "Agent",
            modeDescription:
              "build（执行模式，默认）：可读写文件、执行命令并提交改动。\nplan（规划模式，只读）：仅分析代码并制定方案，不会修改文件或执行命令。",
          },
          ...(current ? { current } : {}),
        }
      }),
    "operation.get": (request: ControlAgent.Request, context: ControlAgent.Context) =>
      guard(false, async () => {
        const payload = record(request.payload) ?? {}
        const operationID = text(payload.operationID) ?? request.operationID
        if (!operationID) return { status: "outcome_unknown" }
        if (!request.sessionID) {
          const createdID = `ses_${createHash("sha256").update(operationID).digest("hex").slice(0, 24)}`
          const rows = catalog(await engine.command("session_catalog"))
          const row = rows.find((entry) => entry.session_id === createdID)
          const created = createdSessions.get(createdID)
        if (row) {
          const proj = text(row.location) ?? created?.projectID
          if (context?.grant) {
            const allowed =
              context.grant.sessionIDs.includes(createdID) ||
              (proj !== undefined && context.grant.projectIDs.includes(proj))
            if (!allowed) throw new ControlAgent.RequestError("forbidden")
          }
          return { status: "completed", data: info(row, created !== undefined, created?.projectID) }
        }
          return { status: "rejected", code: "not_found" }
        }
        const result = record(
          await engine
            .request("input_status", {
              session_id: request.sessionID,
              input_id: ControlHost.inputID(operationID),
            })
            .catch(() => undefined),
        )
        if (!result) return { status: "outcome_unknown" }
        return { status: "accepted", ...result }
      }),
    "session.list": (request: ControlAgent.Request, context: ControlAgent.Context) =>
      guard(false, async () => {
        const payload = record(request.payload) ?? {}
        const search = text(payload.search)?.toLowerCase()
        const limit = Math.min(Math.max(number(payload.limit) ?? 100, 1), 200)
        const start = offset(payload.cursor)
        const visible = options.visible ?? (() => true)
        const grantAllowsMtty =
          !context?.grant ||
          context.grant.projectIDs.includes(MttyBridge.PROJECT_ID) ||
          context.grant.sessionIDs.some((id) => MttyBridge.isSessionID(id))
        const rows = request.projectID === MttyBridge.PROJECT_ID ? [] : catalog(await engine.command("session_catalog"))
        const mttyPanes =
          options.mtty && grantAllowsMtty && (!request.projectID || request.projectID === MttyBridge.PROJECT_ID)
            ? (await options.mtty.listPanes()).filter(
                (pane) =>
                  visible(pane.sessionID) &&
                  (!context?.grant ||
                    context.grant.projectIDs.includes(MttyBridge.PROJECT_ID) ||
                    context.grant.sessionIDs.includes(pane.sessionID)),
              )
            : []
        // A mtty tab hosting a native miao TUI sets its title to the session
        // title (often truncated with `…`). Promote that real miao session to
        // active ("仍然打开") and omit the duplicate terminal pane so mobile
        // opens the full structured miao transcript instead of alt-screen noise.
        const openMiaoSessionIDs = new Set<string>()
        const matchedPaneIDs = new Set<string>()
        for (const pane of mttyPanes) {
          const matchedID = matchMiaoSessionID(pane, rows, createdSessions)
          if (matchedID) {
            openMiaoSessionIDs.add(matchedID)
            matchedPaneIDs.add(pane.paneID)
          }
        }
        const now = Date.now()
        const mttyInfos = mttyPanes
          .filter((pane) => !matchedPaneIDs.has(pane.paneID))
          .filter((pane) => !search || pane.title.toLowerCase().includes(search))
          .map((pane, index) => ({
            id: pane.sessionID,
            title: pane.title,
            projectID: MttyBridge.PROJECT_ID,
            active: true,
            time: {
              created: now - index,
              updated: now - index,
              pinned: now - index,
            },
          }))
        const scoped = rows
          .filter((row) => visible(String(row.session_id)))
          .filter((row) => {
            const sid = String(row.session_id)
            const project = text(row.location) || createdSessions.get(sid)?.projectID || (options.desktopMode ? "default" : undefined)
            if (
              context?.grant &&
              !context.grant.sessionIDs.includes(sid) &&
              (!project || !context.grant.projectIDs.includes(project))
            ) {
              return false
            }
            if (!request.projectID) return true
            return project === request.projectID
          })
        const matched = search
          ? scoped.filter(
              (row) =>
                text(row.title)?.toLowerCase().includes(search) === true ||
                text(record(row.preview)?.text)?.toLowerCase().includes(search) === true,
            )
          : scoped
        const miaoInfos = matched
          .filter((row) => !options.desktopMode || !text(row.parent_session_id))
          .map((row) => {
            const id = String(row.session_id)
            const created = createdSessions.get(id)
            const desktopActive =
              options.desktopMode === true &&
              number(row.archived_at_ms) === undefined &&
              !text(row.parent_session_id)
            const fallbackProject = created?.projectID ?? (options.desktopMode ? "default" : undefined)
            return info(row, desktopActive || openMiaoSessionIDs.has(id) || created !== undefined, fallbackProject)
          })
        const openMiao = miaoInfos
          .filter((item) => item.active)
          .sort((a, b) => {
            const aPin = number(a.time.pinned) ?? 0
            const bPin = number(b.time.pinned) ?? 0
            if (aPin !== bPin) return bPin - aPin
            const aUpd = number(a.time.updated) ?? number(a.time.created) ?? 0
            const bUpd = number(b.time.updated) ?? number(b.time.created) ?? 0
            return bUpd - aUpd
          })
        const closedMiao = miaoInfos.filter((item) => !item.active)
        const all = [...openMiao, ...mttyInfos, ...closedMiao]
        return {
          data: all.slice(start, start + limit),
          cursor: { next: start + limit < all.length ? String(start + limit) : undefined },
        }
      }),
    "session.get": (request: ControlAgent.Request, _context: ControlAgent.Context) =>
      guard(false, async () => {
        if (options.mtty && MttyBridge.isSessionID(request.sessionID)) {
          if ((options.visible ?? (() => true))(request.sessionID) === false)
            throw new ControlAgent.RequestError("not_found")
          const panes = await options.mtty.listPanes()
          const pane = panes.find((entry) => entry.sessionID === request.sessionID)
          if (!pane) throw new ControlAgent.RequestError("not_found")
          const now = Date.now()
          return {
            id: pane.sessionID,
            title: pane.title,
            projectID: MttyBridge.PROJECT_ID,
            active: true,
            time: { created: now, updated: now, pinned: now },
          }
        }
        const rows = catalog(await engine.command("session_catalog"))
        const row = rows.find((entry) => entry.session_id === request.sessionID)
        if (row && (options.visible ?? (() => true))(String(row.session_id)) === false) throw new ControlAgent.RequestError("not_found")
        if (!row) throw new ControlAgent.RequestError("not_found")
        const created = createdSessions.get(String(row.session_id))
        const desktopActive =
          options.desktopMode === true &&
          number(row.archived_at_ms) === undefined &&
          !text(row.parent_session_id)
        const fallbackProject = created?.projectID ?? (options.desktopMode ? "default" : undefined)
        return info(row, desktopActive || created !== undefined, fallbackProject)
      }),
    "session.events": (request: ControlAgent.Request, _context: ControlAgent.Context) =>
      guard(false, async () => {
        const payload = record(request.payload) ?? {}
        const after = Math.max(number(payload.after) ?? 0, 0)
        const before = number(payload.before)
        const tail = payload.tail === true
        const limit = Math.min(Math.max(number(payload.limit) ?? 100, 1), 100)
        const waitMs = Math.min(Math.max(number(payload.waitMs) ?? 0, 0), options.waitMsCeiling ?? DEFAULT_WAIT_MS_CEILING)
        const sleep = options.sleep ?? ((ms: number) => new Promise<void>((resolve) => setTimeout(resolve, ms)))
        const deadline = Date.now() + waitMs
        if (options.mtty && MttyBridge.isSessionID(request.sessionID)) {
          const paneID = MttyBridge.paneIDFromSession(request.sessionID)
          const panes = await options.mtty.listPanes()
          const pane = panes.find((entry) => entry.paneID === paneID)
          const fallbackTitle = pane?.title ?? `[终端] ${paneID}`
          let exitedTranscript = false
          if (pane && options.mtty.readTranscript) {
            const buildTranscript = async () => {
              const snapshot = await options.mtty!.readTranscript!(pane)
              if (!snapshot) return undefined
              const title = snapshot.title ? `[终端] ${snapshot.title}` : fallbackTitle
              const prev = mttyState.get(paneID)
              const now = Date.now()
              let lastAssistantStep = -1
              let lastAnyStep = 0
              for (const turn of snapshot.turns) {
                if (turn.step > lastAnyStep) lastAnyStep = turn.step
                if (turn.role === "assistant" && turn.step > lastAssistantStep) {
                  lastAssistantStep = turn.step
                }
              }
              const normalizedSnapshotStep =
                snapshot.activityStep !== undefined ? Math.max(0, snapshot.activityStep) : undefined
              const suppressed =
                prev?.interruptedStep !== undefined &&
                normalizedSnapshotStep !== undefined &&
                normalizedSnapshotStep === prev.interruptedStep
              const realActivity = suppressed ? "" : (snapshot.activity ?? "")
              const lastTurn = snapshot.turns[snapshot.turns.length - 1]
              const hasNewAssistantTurn =
                prev?.submittedAssistantStep !== undefined && lastAssistantStep > prev.submittedAssistantStep
              const inSubmitGrace =
                !realActivity &&
                !snapshot.pendingQuestion &&
                !hasNewAssistantTurn &&
                prev?.interruptedAt === undefined &&
                prev?.submittedAt !== undefined &&
                now - prev.submittedAt < MTTY_SUBMIT_GRACE_MS
              const awaitingUserReply =
                !realActivity &&
                !snapshot.settled &&
                !inSubmitGrace &&
                !snapshot.pendingQuestion &&
                prev?.interruptedAt === undefined &&
                lastTurn?.role === "user" &&
                now - lastTurn.timestamp >= 0 &&
                now - lastTurn.timestamp < MTTY_AWAITING_REPLY_MS
              const activityText =
                realActivity || (inSubmitGrace ? "已收到，正在处理…" : awaitingUserReply ? "正在思考…" : "")
              const activeStep = realActivity
                ? (normalizedSnapshotStep ?? lastAnyStep + 1)
                : inSubmitGrace || awaitingUserReply
                  ? Math.max(prev?.liveStep ?? 0, lastAnyStep + 1)
                  : undefined

              // Assign strictly monotonic sequence bases so a live activity bubble can
              // never advance a client's cursor past a subsequent durable user/assistant turn.
              const turnSeqByKey = new Map(prev?.turnSeqByKey ?? [])
              let nextSeqBase = prev?.nextSeqBase ?? 10
              const liveRecords: MttyLiveRecord[] = [...(prev?.liveRecords ?? [])]
              const hasNewTurns = snapshot.turns.some((turn) => !turnSeqByKey.has(`${turn.role}:${turn.step}`))

              const openIndex = liveRecords.findIndex((entry) => entry.endBaseSeq === undefined)
              if (openIndex >= 0) {
                const openRecord = liveRecords[openIndex]!
                if (activeStep === undefined || openRecord.step !== activeStep || hasNewTurns) {
                  liveRecords[openIndex] = {
                    ...openRecord,
                    endBaseSeq: nextSeqBase,
                    endedAt: now,
                  }
                  nextSeqBase += 10
                }
              }

              for (const turn of snapshot.turns) {
                const key = `${turn.role}:${turn.step}`
                if (!turnSeqByKey.has(key)) {
                  const base = Math.max((Math.max(0, turn.step) + 1) * 10, nextSeqBase)
                  turnSeqByKey.set(key, base)
                  nextSeqBase = base + 10
                }
              }

              let activeRecord = liveRecords.find((entry) => entry.endBaseSeq === undefined)
              if (activeStep !== undefined && !activeRecord) {
                const livePrefix = snapshot.source === "miao" ? "miao" : "agy"
                const baseID = `${livePrefix}_live_${activeStep}`
                const usedIDs = new Set(liveRecords.map((entry) => entry.id))
                const id = usedIDs.has(baseID) ? `${baseID}_${nextSeqBase}` : baseID
                activeRecord = {
                  id,
                  step: activeStep,
                  startBaseSeq: nextSeqBase,
                  startedAt: now,
                }
                liveRecords.push(activeRecord)
                if (liveRecords.length > 50) {
                  liveRecords.splice(0, liveRecords.length - 50)
                }
                nextSeqBase += 10
              }

              const liveKey = liveRecords
                .map((entry) => `${entry.id}:${entry.startBaseSeq}:${entry.endBaseSeq ?? "open"}`)
                .join(",")
              const pendingQuestionID = snapshot.pendingQuestion?.id
              const stateKey = `${turnSeqByKey.size}:${liveKey}:${pendingQuestionID ?? ""}`
              const changed =
                !prev ||
                prev.activity !== activityText ||
                prev.text !== stateKey ||
                prev.pendingQuestionID !== pendingQuestionID
              const keepSubmitted = inSubmitGrace
              const next: MttyPaneState = changed
                ? {
                    revision: (prev?.revision ?? 0) + 1,
                    text: stateKey,
                    activity: activityText,
                    activityStep: activeStep,
                    liveStep: activeStep,
                    turnSeqByKey,
                    liveRecords,
                    nextSeqBase,
                    pendingQuestionID,
                    interruptedStep: activeStep !== undefined ? undefined : prev?.interruptedStep,
                    interruptedAt: activeStep !== undefined ? undefined : prev?.interruptedAt,
                    lastAssistantStep,
                    submittedAt: keepSubmitted ? prev?.submittedAt : undefined,
                    submittedAssistantStep: keepSubmitted ? prev?.submittedAssistantStep : undefined,
                    submittedScreenText: undefined,
                    updatedAt: now,
                  }
                : {
                    ...prev,
                    turnSeqByKey,
                    liveRecords,
                    nextSeqBase,
                    lastAssistantStep,
                    ...(keepSubmitted ? {} : { submittedAt: undefined, submittedAssistantStep: undefined }),
                  }
              mttyState.set(paneID, next)

              const events: ControlProjection.Event[] = [
                {
                  type: "session.next.info.updated",
                  durable: { seq: 1, aggregateID: request.sessionID!, version: 1 },
                  data: { sessionID: request.sessionID!, title },
                },
              ]
              const transcriptAgent = snapshot.source === "miao" ? "miao" : "agy"
              const transcriptModel = snapshot.source === "miao" ? "miao" : "antigravity"
              for (const turn of snapshot.turns) {
                const base = turnSeqByKey.get(`${turn.role}:${turn.step}`)!
                if (turn.role === "user") {
                  events.push({
                    type: "session.next.prompted",
                    durable: { seq: base + 1, aggregateID: request.sessionID!, version: 1 },
                    data: {
                      sessionID: request.sessionID!,
                      messageID: `${transcriptAgent}_u_${turn.step}`,
                      prompt: { text: turn.text },
                      timestamp: turn.timestamp,
                    },
                  })
                  continue
                }
                const messageID = `${transcriptAgent}_a_${turn.step}`
                const textID = `t_${turn.step}`
                events.push(
                  {
                    type: "session.next.step.started",
                    durable: { seq: base + 1, aggregateID: request.sessionID!, version: 1 },
                    data: {
                      sessionID: request.sessionID!,
                      assistantMessageID: messageID,
                      agent: transcriptAgent,
                      model: transcriptModel,
                      timestamp: turn.timestamp,
                    },
                  },
                  {
                    type: "session.next.text.started",
                    durable: { seq: base + 2, aggregateID: request.sessionID!, version: 1 },
                    data: {
                      sessionID: request.sessionID!,
                      assistantMessageID: messageID,
                      textID,
                      timestamp: turn.timestamp,
                    },
                  },
                  {
                    type: "session.next.text.ended",
                    durable: { seq: base + 3, aggregateID: request.sessionID!, version: 1 },
                    data: {
                      sessionID: request.sessionID!,
                      assistantMessageID: messageID,
                      textID,
                      text: turn.text,
                      timestamp: turn.timestamp,
                    },
                  },
                  {
                    type: "session.next.step.ended",
                    durable: { seq: base + 4, aggregateID: request.sessionID!, version: 1 },
                    data: {
                      sessionID: request.sessionID!,
                      assistantMessageID: messageID,
                      finish: "stop",
                      timestamp: turn.timestamp,
                    },
                  },
                )
              }
              for (const entry of liveRecords) {
                events.push(
                  {
                    type: "session.next.step.started",
                    durable: { seq: entry.startBaseSeq, aggregateID: request.sessionID!, version: 1 },
                    data: {
                      sessionID: request.sessionID!,
                      assistantMessageID: entry.id,
                      agent: transcriptAgent,
                      model: transcriptModel,
                      timestamp: entry.startedAt,
                    },
                  },
                  {
                    type: "session.next.reasoning.started",
                    durable: { seq: entry.startBaseSeq + 1, aggregateID: request.sessionID!, version: 1 },
                    data: {
                      sessionID: request.sessionID!,
                      assistantMessageID: entry.id,
                      reasoningID: "activity",
                      timestamp: entry.startedAt,
                    },
                  },
                )
                if (entry.endBaseSeq !== undefined) {
                  const endedAt = entry.endedAt ?? next.updatedAt
                  events.push(
                    {
                      type: "session.next.reasoning.ended",
                      durable: { seq: entry.endBaseSeq, aggregateID: request.sessionID!, version: 1 },
                      data: {
                        sessionID: request.sessionID!,
                        assistantMessageID: entry.id,
                        reasoningID: "activity",
                        text: "",
                        timestamp: endedAt,
                      },
                    },
                    {
                      type: "session.next.step.ended",
                      durable: { seq: entry.endBaseSeq + 1, aggregateID: request.sessionID!, version: 1 },
                      data: {
                        sessionID: request.sessionID!,
                        assistantMessageID: entry.id,
                        finish: "cancelled",
                        timestamp: endedAt,
                      },
                    },
                  )
                }
              }
              const live = activeRecord
                ? {
                    epoch: mttyEpoch,
                    revision: next.revision,
                    messageID: activeRecord.id,
                    parts: [{ id: "activity", kind: "reasoning", text: activityText, truncated: false }],
                  }
                : undefined
              events.sort((a, b) => a.durable.seq - b.durable.seq)
              return { events, changed, live }
            }
            const first = await buildTranscript()
            if (first) {
              if (before !== undefined && before > 0) {
                const { page, hasEarlier, oldestSeq } = boundedEarlierPage(first.events, before, limit)
                return {
                  data: page,
                  cursor: page.length ? page[page.length - 1]!.durable.seq : 0,
                  hasMore: false,
                  hasEarlier,
                  ...(oldestSeq !== undefined ? { oldestSeq } : {}),
                }
              }
              if (tail && after === 0) {
                const { page, hasEarlier, oldestSeq } = boundedTailPage(first.events, limit)
                return {
                  data: page,
                  cursor: page.length ? page[page.length - 1]!.durable.seq : 0,
                  hasMore: false,
                  hasEarlier,
                  ...(oldestSeq !== undefined ? { oldestSeq } : {}),
                  ...(first.live ? { live: first.live } : {}),
                }
              }
              for (let current = first; ; ) {
                const { page, hasMore } = boundedSparsePage(current.events, after, limit)
                if (page.length > 0 || current.changed || Date.now() >= deadline) {
                  return {
                    data: page,
                    cursor: page.length ? page[page.length - 1]!.durable.seq : after,
                    hasMore,
                    ...(current.live ? { live: current.live } : {}),
                  }
                }
                await sleep(Math.min(150, Math.max(0, deadline - Date.now())))
                const refreshed = await buildTranscript()
                if (!refreshed) {
                  exitedTranscript = true
                  break
                }
                current = refreshed
              }
            }
          }
          const title = fallbackTitle
          const messageID = `mtty_screen_${paneID}`
          const readLive = async () => {
            const screen = await options.mtty!.readScreen(paneID)
            const displayText =
              screen.text || "已进入 mtty 终端，可直接输入终端命令，或输入 agy / codex / claude / miao 启动对应 AI。"
            const prev = mttyState.get(paneID)
            const now = Date.now()
            const inInterruptCooldown =
              prev?.interruptedAt !== undefined && now - prev.interruptedAt < MTTY_INTERRUPT_COOLDOWN_MS
            const realScreenActivity = inInterruptCooldown ? "" : (screen.activity ?? "")
            const inScreenSubmitGrace =
              !inInterruptCooldown &&
              !realScreenActivity &&
              prev?.submittedAt !== undefined &&
              now - prev.submittedAt < MTTY_SCREEN_SUBMIT_GRACE_MS &&
              displayText === (prev.submittedScreenText ?? prev.text)
            const activityText = realScreenActivity || (inScreenSubmitGrace ? "已收到，正在处理…" : "")
            const changed = !prev || prev.text !== displayText || prev.activity !== activityText
            const next: MttyPaneState = changed
              ? {
                  revision: (prev?.revision ?? 0) + 1,
                  text: displayText,
                  activity: activityText,
                  turnSeqByKey: prev?.turnSeqByKey ?? new Map(),
                  liveRecords: prev?.liveRecords ?? [],
                  nextSeqBase: prev?.nextSeqBase ?? 10,
                  interruptedStep: activityText ? undefined : prev?.interruptedStep,
                  interruptedAt: activityText ? undefined : prev?.interruptedAt,
                  submittedAt: inScreenSubmitGrace ? prev?.submittedAt : undefined,
                  submittedScreenText: inScreenSubmitGrace ? prev?.submittedScreenText : undefined,
                  updatedAt: now,
                }
              : prev
            mttyState.set(paneID, next)
            return {
              changed,
              live: {
                epoch: mttyEpoch,
                revision: next.revision,
                messageID,
                parts: [
                  { id: "screen", kind: "text", text: next.text, truncated: screen.truncated },
                  { id: "activity", kind: "reasoning", text: next.activity, truncated: false },
                ],
              },
            }
          }
          const initial: ControlProjection.Event[] = [
            {
              type: "session.next.info.updated",
              durable: { seq: 1, aggregateID: request.sessionID, version: 1 },
              data: { sessionID: request.sessionID, title },
            },
            {
              type: "session.next.step.started",
              durable: { seq: 2, aggregateID: request.sessionID, version: 1 },
              data: { sessionID: request.sessionID, assistantMessageID: messageID, agent: "mtty", model: "terminal", timestamp: Date.now() },
            },
            {
              type: "session.next.text.started",
              durable: { seq: 3, aggregateID: request.sessionID, version: 1 },
              data: { sessionID: request.sessionID, assistantMessageID: messageID, textID: "screen", timestamp: Date.now() },
            },
            {
              type: "session.next.reasoning.started",
              durable: { seq: 4, aggregateID: request.sessionID, version: 1 },
              data: { sessionID: request.sessionID, assistantMessageID: messageID, reasoningID: "activity", timestamp: Date.now() },
            },
          ]
          if (before !== undefined && before > 0) {
            return { data: [], cursor: 0, hasMore: false, hasEarlier: false }
          }
          if (after < initial.length) {
            const { live } = await readLive()
            const page = initial.slice(after, after + limit)
            return {
              data: page,
              cursor: page.length ? page[page.length - 1]!.durable.seq : initial.length,
              hasMore: after + page.length < initial.length,
              live,
            }
          }
          for (;;) {
            const { changed, live } = await readLive()
            if (exitedTranscript || changed || Date.now() >= deadline) {
              return { data: [], cursor: initial.length, hasMore: false, live }
            }
            await sleep(Math.min(150, Math.max(0, deadline - Date.now())))
          }
        }
        for (;;) {
          const snapshot = record(await engine.request("snapshot", { session_id: request.sessionID })) ?? {}
          const workspace = await resolveSessionWorkspace(request.sessionID!, snapshot)
          const projection = ControlProjection.history(request.sessionID!, messages(snapshot), {
            ...(text(snapshot.title) === undefined ? {} : { title: text(snapshot.title) }),
            ...(workspace === undefined ? {} : { workspace }),
          })
          if (before !== undefined && before > 0) {
            const { page, hasEarlier, oldestSeq } = boundedEarlierPage(projection.data, before, limit)
            return {
              data: page,
              cursor: page.length ? page[page.length - 1]!.durable.seq : 0,
              hasMore: false,
              hasEarlier,
              ...(oldestSeq !== undefined ? { oldestSeq } : {}),
            }
          }
          if (tail && after === 0) {
            const { page, hasEarlier, oldestSeq } = boundedTailPage(projection.data, limit)
            return {
              data: page,
              cursor: page.length ? page[page.length - 1]!.durable.seq : 0,
              hasMore: false,
              hasEarlier,
              ...(oldestSeq !== undefined ? { oldestSeq } : {}),
            }
          }
          if (projection.cursor > after || Date.now() >= deadline) {
            const page = boundedPage(projection.data, after, limit)
            return {
              data: page,
              cursor: page.length ? page[page.length - 1]!.durable.seq : Math.min(after, projection.cursor),
              hasMore: after + page.length < projection.cursor,
            }
          }
          await sleep(Math.min(150, Math.max(0, deadline - Date.now())))
        }
      }),
    "session.pending": (request: ControlAgent.Request, _context: ControlAgent.Context) =>
      guard(false, async () => {
        if (options.mtty && MttyBridge.isSessionID(request.sessionID)) {
          const paneID = MttyBridge.paneIDFromSession(request.sessionID)
          const questions = options.mtty.listQuestions
            ? await options.mtty.listQuestions(paneID).catch(() => [])
            : []
          const active = questions.length === 0 && Boolean(mttyState.get(paneID)?.activity)
          return {
            execution: active ? { type: "running", executionID: request.sessionID } : { type: "idle" },
            permissions: [],
            questions,
            inputs: { data: [] },
          }
        }
        const snapshot =
          record(await engine.request("snapshot", { session_id: request.sessionID, metadata_only: true })) ?? {}
        const active = text(snapshot.active_run)
        const questions = Array.isArray(snapshot.questions)
          ? snapshot.questions.filter(isRow).map(normalizePendingQuestion)
          : []
        const permissions = Array.isArray(snapshot.approvals)
          ? snapshot.approvals.filter(isRow).map(normalizePendingApproval)
          : []
        let lastError: { seq: number; message: string } | undefined
        if (!active && permissions.length === 0 && questions.length === 0) {
          const cursor = number(snapshot.cursor) ?? 0
          if (cursor > 0) {
            const recentAfter = Math.max(0, cursor - 20)
            const recentEvents = await engine
              .request("events", { session_id: request.sessionID, after: recentAfter })
              .catch(() => [])
            if (Array.isArray(recentEvents)) {
              lastError = extractTrailingRunFailure(recentEvents.filter(isRow))
            }
          }
        }
        return {
          execution: active ? { type: "running", executionID: active } : { type: "idle" },
          permissions,
          questions,
          ...(lastError ? { lastError } : {}),
          inputs: {
            data: Array.isArray(snapshot.pending)
              ? snapshot.pending.filter(isRow).map((input) => ({
                  ...input,
                  id: input.input_id,
                }))
              : [],
          },
        }
      }),
    "permission.reply": (request: ControlAgent.Request, _context: ControlAgent.Context) =>
      guard(true, async () => {
        const payload = record(request.payload) ?? {}
        const requestID = text(payload.requestID)?.trim() ?? text(payload.id)?.trim()
        const reply = text(payload.reply)?.trim()?.toLowerCase()
        if (!requestID || !reply) throw new ControlAgent.RequestError("invalid_request")
        const isDeny = reply === "reject" || reply === "deny"
        const isPersistent = reply === "always"
        const isAllow = reply === "once" || reply === "allow" || isPersistent
        if (!isDeny && !isAllow) throw new ControlAgent.RequestError("invalid_request")
        const snapshot =
          record(await engine.request("snapshot", { session_id: request.sessionID, metadata_only: true })) ?? {}
        const approvals = Array.isArray(snapshot.approvals) ? snapshot.approvals.filter(isRow) : []
        const matched = approvals.find(
          (entry) => text(entry.request_id) === requestID || text(entry.id) === requestID,
        )
        if (!matched) {
          return { status: "completed" }
        }
        const inputHash = text(matched.input_hash)
        const policyRevision = text(matched.policy_revision)
        const resolvedRequestID = text(matched.request_id) ?? requestID
        if (!inputHash || !policyRevision) {
          throw new ControlAgent.RequestError("invalid_request")
        }
        const response: Record<string, unknown> = {
          request_id: resolvedRequestID,
          input_hash: inputHash,
          policy_revision: policyRevision,
          decision: isDeny ? "deny" : "allow",
          ...(matched.matcher !== undefined ? { matcher: matched.matcher } : {}),
        }
        await engine.request(isPersistent && !isDeny ? "approve_persistent" : "approve", {
          session_id: request.sessionID,
          response,
        })
        return { status: "completed" }
      }),
    "question.reply": (request: ControlAgent.Request, _context: ControlAgent.Context) =>
      guard(true, async () => {
        const payload = record(request.payload) ?? {}
        const requestID = text(payload.requestID)?.trim()
        if (!requestID) throw new ControlAgent.RequestError("invalid_request")
        const reject = payload.reject === true
        const rawAnswers = Array.isArray(payload.answers)
          ? payload.answers.map((entry) =>
              Array.isArray(entry)
                ? entry.filter((item): item is string => typeof item === "string")
                : [],
            )
          : undefined
        if (!reject && !rawAnswers) throw new ControlAgent.RequestError("invalid_request")
        if (options.mtty && MttyBridge.isSessionID(request.sessionID)) {
          if (!options.mtty.replyQuestion) {
            throw new ControlAgent.RequestError("invalid_request")
          }
          const paneID = MttyBridge.paneIDFromSession(request.sessionID)
          await options.mtty.replyQuestion(paneID, {
            requestID,
            ...(rawAnswers ? { answers: rawAnswers } : {}),
            ...(reject ? { reject: true } : {}),
          })
          const prev = mttyState.get(paneID)
          if (prev) {
            mttyState.set(paneID, {
              ...prev,
              revision: prev.revision + 1,
              pendingQuestionID: undefined,
              updatedAt: Date.now(),
            })
          }
          return { status: "completed" }
        }
        const snapshot =
          record(await engine.request("snapshot", { session_id: request.sessionID, metadata_only: true })) ?? {}
        const pendingQuestions = Array.isArray(snapshot.questions) ? snapshot.questions.filter(isRow) : []
        const matched = pendingQuestions.find(
          (item) => text(item.question_id) === requestID || text(item.id) === requestID,
        )
        if (!matched) throw new ControlAgent.RequestError("not_found")
        const questionID = text(matched.question_id) ?? text(matched.id) ?? requestID
        const inputHash = text(matched.input_hash) ?? ""
        if (reject) {
          await engine.request("reject_question", {
            session_id: request.sessionID,
            rejection: { question_id: questionID, input_hash: inputHash },
          })
        } else {
          const normalizedMatched = normalizePendingQuestion(matched)
          const questionMeta = Array.isArray(normalizedMatched.questions)
            ? normalizedMatched.questions.filter(isRow)
            : []
          const coercedAnswers = (rawAnswers ?? []).map((ans, index) => {
            const meta = questionMeta[index]
            const isMulti = meta?.multiSelect === true
            const allowCustom = meta?.custom !== false
            if (!isMulti && ans.length > 1) {
              return allowCustom ? [ans.join("；")] : [ans[0]!]
            }
            return ans
          })
          await engine.request("answer_question", {
            session_id: request.sessionID,
            answer: { question_id: questionID, input_hash: inputHash, answers: coercedAnswers },
          })
        }
        return { status: "completed" }
      }),
    "session.rename": (request: ControlAgent.Request, _context: ControlAgent.Context) =>
      guard(true, async () => {
        const payload = record(request.payload) ?? {}
        const title = text(payload.title)
        if (!title) throw new ControlAgent.RequestError("invalid_request")
        await engine.request("rename", { session_id: request.sessionID, title })
        return { status: "completed" }
      }),
    "session.pin": (request: ControlAgent.Request, _context: ControlAgent.Context) =>
      guard(true, async () => {
        const payload = record(request.payload) ?? {}
        if (typeof payload.pinned !== "boolean") throw new ControlAgent.RequestError("invalid_request")
        await engine.request("pin", { session_id: request.sessionID, pinned: payload.pinned })
        return { status: "completed" }
      }),
    "session.archive": (request: ControlAgent.Request, _context: ControlAgent.Context) =>
      guard(true, async () => {
        const payload = record(request.payload) ?? {}
        if (typeof payload.archived !== "boolean") throw new ControlAgent.RequestError("invalid_request")
        await engine.request("archive", { session_id: request.sessionID, archived: payload.archived })
        return { status: "completed" }
      }),
    "session.remove": (request: ControlAgent.Request, _context: ControlAgent.Context) =>
      guard(true, async () => {
        if (!request.sessionID) throw new ControlAgent.RequestError("invalid_request")
        const payload = record(request.payload) ?? {}
        const closeOnly = payload.closeOnly === true
        if (options.mtty && MttyBridge.isSessionID(request.sessionID)) {
          if (!options.mtty.closePane) {
            throw new ControlAgent.RequestError("invalid_request")
          }
          const paneID = MttyBridge.paneIDFromSession(request.sessionID)
          await options.mtty.closePane(paneID)
          mttyState.delete(paneID)
          return { status: "completed" }
        }
        if (options.mtty?.closePane) {
          const [rows, panes] = await Promise.all([
            engine.command("session_catalog").then(catalog).catch(() => []),
            options.mtty.listPanes().catch(() => []),
          ])
          const matchedPanes = panes.filter(
            (pane) => matchMiaoSessionID(pane, rows, createdSessions) === request.sessionID,
          )
          for (const pane of matchedPanes) {
            if (closeOnly) {
              await options.mtty.closePane(pane.paneID)
            } else {
              await options.mtty.closePane(pane.paneID).catch(() => {})
            }
            mttyState.delete(pane.paneID)
          }
        }
        if (closeOnly) {
          createdSessions.delete(request.sessionID)
          return { status: "completed" }
        }
        await engine.request("remove", { session_id: request.sessionID })
        createdSessions.delete(request.sessionID)
        return { status: "completed" }
      }),
    "session.switchAgent": (request: ControlAgent.Request, _context: ControlAgent.Context) =>
      guard(true, async () => {
        const payload = record(request.payload) ?? {}
        const agent = text(payload.agent)?.trim()
        if (!agent) throw new ControlAgent.RequestError("invalid_request")
        if (options.mtty && MttyBridge.isSessionID(request.sessionID)) {
          if (!options.mtty.switchAgent) {
            throw new ControlAgent.RequestError("invalid_request")
          }
          try {
            await options.mtty.switchAgent(MttyBridge.paneIDFromSession(request.sessionID), agent)
            return { status: "completed" }
          } catch (error) {
            const msg = error instanceof Error ? error.message : ""
            if (msg === "terminal_busy") throw new ControlAgent.RequestError("conflict")
            throw new ControlAgent.RequestError("invalid_request")
          }
        }
        if (agent === "build" || agent === "plan") {
          await engine.request("mode", { session_id: request.sessionID, mode: agent })
        } else {
          await engine.request("select_agent", { session_id: request.sessionID, agent: { name: agent } })
        }
        return { status: "completed" }
      }),
    "session.switchModel": (request: ControlAgent.Request, _context: ControlAgent.Context) =>
      guard(true, async () => {
        const payload = record(request.payload) ?? {}
        const modelPayload = record(payload.model)
        const id = text(modelPayload?.id)?.trim()
        const providerID = text(modelPayload?.providerID)?.trim()
        const variant = text(modelPayload?.variant)?.trim()
        if (!id) throw new ControlAgent.RequestError("invalid_request")
        if (options.mtty && MttyBridge.isSessionID(request.sessionID)) {
          if (!options.mtty.switchModel) {
            throw new ControlAgent.RequestError("invalid_request")
          }
          try {
            await options.mtty.switchModel(MttyBridge.paneIDFromSession(request.sessionID), id, variant)
            return { status: "completed" }
          } catch (error) {
            const msg = error instanceof Error ? error.message : ""
            if (msg === "terminal_busy") throw new ControlAgent.RequestError("conflict")
            throw new ControlAgent.RequestError("invalid_request")
          }
        }
        const entries = parseModelCatalog(await engine.command("model_catalog"))
        const matched =
          entries.find((entry) => entry.id === id && (!providerID || entry.providerID === providerID)) ??
          entries.find((entry) => entry.model === id && (!providerID || entry.providerID === providerID))
        if (!matched) throw new ControlAgent.RequestError("not_found")
        const binding = {
          protocol: matched.protocol,
          model: matched.model,
          ...(matched.routeID ? { route_id: matched.routeID } : {}),
          ...(variant ? { variant } : {}),
        }
        await engine.request("select_model", {
          session_id: request.sessionID,
          binding,
        })
        lastValidModelBinding = binding
        return { status: "completed" }
      }),
    "session.interrupt": (request: ControlAgent.Request, _context: ControlAgent.Context) =>
      guard(true, async () => {
        if (options.mtty && MttyBridge.isSessionID(request.sessionID)) {
          const paneID = MttyBridge.paneIDFromSession(request.sessionID)
          const prev = mttyState.get(paneID)
          const now = Date.now()
          // Guard against duplicate interrupts (e.g. rapid double-taps or already-idle
          // panes) so a second signal cannot trigger double-Esc / double-Ctrl+C exit.
          const recentlyInterrupted = prev?.interruptedAt !== undefined && now - prev.interruptedAt < MTTY_INTERRUPT_COOLDOWN_MS
          const alreadyStopped = prev?.interruptedAt !== undefined && !prev.activity
          if (recentlyInterrupted || alreadyStopped) {
            return { status: "completed" }
          }
          await options.mtty.interrupt(paneID)
          let nextSeqBase = prev?.nextSeqBase ?? 10
          const liveRecords = (prev?.liveRecords ?? []).map((entry) => {
            if (entry.endBaseSeq !== undefined) return entry
            const endBaseSeq = nextSeqBase
            nextSeqBase += 10
            return { ...entry, endBaseSeq, endedAt: now }
          })
          mttyState.set(paneID, {
            revision: (prev?.revision ?? 0) + 1,
            text: prev?.text ?? "",
            activity: "",
            activityStep: undefined,
            liveStep: undefined,
            turnSeqByKey: prev?.turnSeqByKey ?? new Map(),
            liveRecords,
            nextSeqBase,
            interruptedStep: prev?.activityStep ?? prev?.liveStep,
            interruptedAt: now,
            updatedAt: now,
          })
          return { status: "completed" }
        }
        const payload = record(request.payload) ?? {}
        const run = text(payload.executionID)
        const result = record(
          run
            ? await engine.request("cancel_if", { session_id: request.sessionID, run_id: run })
            : await engine.request("cancel", { session_id: request.sessionID }),
        )
        if (result?.accepted === false) return { status: "rejected", code: "conflict" }
        return { status: "completed" }
      }),
  } satisfies Partial<Record<ControlAgent.Method, ControlAgent.Handler>>
  stopHandles.set(result, stopDirectResources)
  return result
}

function boundedPage(events: ReadonlyArray<ControlProjection.Event>, after: number, limit: number) {
  const page: ControlProjection.Event[] = []
  let bytes = 0
  const end = Math.min(events.length, after + limit)
  for (let index = after; index < end; index++) {
    const event = compactEvent(events[index]!)
    const size = Buffer.byteLength(JSON.stringify(event), "utf8")
    if (page.length > 0 && bytes + size > MAX_PAGE_BYTES) break
    page.push(event)
    bytes += size
  }
  return page
}

function boundedSparsePage(data: readonly ControlProjection.Event[], after: number, limit: number) {
  const remaining = data.filter((event) => event.durable.seq > after)
  const page: ControlProjection.Event[] = []
  let bytes = 0
  for (const raw of remaining.slice(0, limit)) {
    const event = compactEvent(raw)
    const size = Buffer.byteLength(JSON.stringify(event), "utf8")
    if (page.length > 0 && bytes + size > MAX_PAGE_BYTES) break
    page.push(event)
    bytes += size
  }
  return { page, hasMore: remaining.length > page.length }
}

const EVENT_HEADER_TYPES = new Set(["session.next.created", "session.next.info.updated"])
const EVENT_BOUNDARY_TYPES = new Set([
  "session.next.prompted",
  "session.next.step.started",
  "session.next.agent.switched",
  "session.next.model.switched",
  "session.next.context.updated",
  "session.next.synthetic",
  "session.next.shell.started",
])

function groupEventsByTurn(events: readonly ControlProjection.Event[]): ControlProjection.Event[][] {
  const groups: ControlProjection.Event[][] = []
  for (const event of events) {
    if (groups.length === 0 || EVENT_BOUNDARY_TYPES.has(event.type)) {
      groups.push([event])
    } else {
      groups[groups.length - 1]!.push(event)
    }
  }
  return groups
}

function selectTrailingGroups(
  groups: readonly ControlProjection.Event[][],
  maxEvents: number,
  maxBytes: number,
): { readonly events: ControlProjection.Event[]; readonly hasEarlier: boolean; readonly oldestSeq?: number } {
  const chosen: ControlProjection.Event[][] = []
  let count = 0
  let bytes = 0
  let firstIndex = groups.length
  for (let i = groups.length - 1; i >= 0; i -= 1) {
    const compacted = groups[i]!.map(compactEvent)
    const groupBytes = compacted.reduce((sum, item) => sum + Buffer.byteLength(JSON.stringify(item), "utf8"), 0)
    if (chosen.length > 0 && (count + compacted.length > maxEvents || bytes + groupBytes > maxBytes)) {
      break
    }
    if (chosen.length === 0 && compacted.length > maxEvents) {
      // Keep the boundary starter event (e.g. session.next.step.started) plus the
      // trailing events so mobile SessionTimeline always materializes the message
      // and oldestSeq advances cleanly past this oversized group.
      const trimmed =
        maxEvents > 1 ? [compacted[0]!, ...compacted.slice(-(maxEvents - 1))] : compacted.slice(-1)
      chosen.push(trimmed)
      count += trimmed.length
      bytes += groupBytes
      firstIndex = i
      break
    }
    chosen.push(compacted)
    count += compacted.length
    bytes += groupBytes
    firstIndex = i
  }
  chosen.reverse()
  const flat = chosen.flat()
  return {
    events: flat,
    hasEarlier: firstIndex > 0,
    oldestSeq: flat[0]?.durable.seq,
  }
}

function boundedTailPage(data: readonly ControlProjection.Event[], limit: number) {
  const headers: ControlProjection.Event[] = []
  const body: ControlProjection.Event[] = []
  for (const event of data) {
    if (EVENT_HEADER_TYPES.has(event.type) && body.length === 0) {
      headers.push(compactEvent(event))
    } else {
      body.push(event)
    }
  }
  const headerBytes = headers.reduce((sum, item) => sum + Buffer.byteLength(JSON.stringify(item), "utf8"), 0)
  const groups = groupEventsByTurn(body)
  const budgetEvents = Math.max(1, limit - headers.length)
  const budgetBytes = Math.max(16 * 1024, MAX_PAGE_BYTES - headerBytes)
  const selected = selectTrailingGroups(groups, budgetEvents, budgetBytes)
  return {
    page: [...headers, ...selected.events],
    hasEarlier: selected.hasEarlier,
    oldestSeq: selected.oldestSeq,
  }
}

function boundedEarlierPage(data: readonly ControlProjection.Event[], before: number, limit: number) {
  const body = data.filter((event) => !EVENT_HEADER_TYPES.has(event.type) && event.durable.seq < before)
  const groups = groupEventsByTurn(body)
  const selected = selectTrailingGroups(groups, limit, MAX_PAGE_BYTES)
  return {
    page: selected.events,
    hasEarlier: selected.hasEarlier,
    oldestSeq: selected.oldestSeq,
  }
}

function compactEvent(event: ControlProjection.Event): ControlProjection.Event {
  const data = { ...event.data }
  if (typeof data.text === "string" && data.text.length > MAX_EVENT_TEXT_CHARS) {
    data.text = `${data.text.slice(0, MAX_EVENT_TEXT_CHARS)}\n…[输出过长已截断]`
  }
  if (Array.isArray(data.content)) {
    data.content = data.content.map((part) => {
      if (typeof part !== "object" || part === null) return part
      const entry = part as Record<string, unknown>
      if (typeof entry.text === "string" && entry.text.length > MAX_EVENT_TEXT_CHARS) {
        return { ...entry, text: `${entry.text.slice(0, MAX_EVENT_TEXT_CHARS)}\n…[输出过长已截断]` }
      }
      return part
    })
  }
  return { ...event, data }
}

type BrowseEntry = {
  readonly name: string
  readonly path: string
  readonly kind: "drive" | "home" | "folder"
  readonly childCount?: number
}

const SENSITIVE_PATH_SEGMENTS = new Set([
  ".ssh",
  ".gnupg",
  ".aws",
  ".kube",
  ".netrc",
  ".npmrc",
  ".pypirc",
  ".git-credentials",
])

const SENSITIVE_FILE_NAMES = new Set([
  "devices.json",
  "remote-host.json",
  "miao-account.json",
  "id_rsa",
  "id_ed25519",
  "id_ecdsa",
  "id_dsa",
  "authorized_keys",
])

function isSensitiveHostPath(resolved: string): boolean {
  const parts = resolved.split(/[\\/]+/).filter(Boolean)
  for (const part of parts) {
    const lower = part.toLowerCase()
    if (SENSITIVE_PATH_SEGMENTS.has(lower)) return true
  }
  const base = (parts.at(-1) ?? "").toLowerCase()
  if (SENSITIVE_FILE_NAMES.has(base)) return true
  if (parts.length >= 2) {
    const parent = parts[parts.length - 2]!.toLowerCase()
    if (parent === ".docker" && base === "config.json") return true
    if (parent === "miao" && (base === "miao.db" || base === "credential.db" || base.endsWith(".sqlite"))) {
      return true
    }
  }
  return false
}

async function resolveCanonicalForCheck(target: string): Promise<string> {
  const real = await realpath(target).catch(() => undefined)
  if (real) return real
  const parentReal = await realpath(path.dirname(target)).catch(() => undefined)
  return parentReal ? path.join(parentReal, path.basename(target)) : path.resolve(target)
}

function isWithinRoot(candidate: string, root: string): boolean {
  const rel = path.relative(root, candidate)
  return rel === "" || (!rel.startsWith("..") && !path.isAbsolute(rel))
}

async function assertPathAllowedForGrant(
  target: string,
  grant: { readonly projectIDs: ReadonlyArray<string> } | undefined,
  isDownload: boolean,
): Promise<void> {
  const canonical = await resolveCanonicalForCheck(target)
  if (isSensitiveHostPath(canonical)) {
    throw new ControlAgent.RequestError("forbidden")
  }
  if (!grant) return
  // Full-host grants (mtty terminal or Desktop "default" workspace sentinel) allow
  // browsing and downloading user workspaces (sensitive paths are strictly blocked above),
  // while narrow project-scoped grants confine downloads/listings to granted projects + uploads/.
  if (grant.projectIDs.includes(MttyBridge.PROJECT_ID) || grant.projectIDs.includes("default")) return
  if (!isDownload && grant.projectIDs.length === 0) return
  const allowedRoots: string[] = []
  const uploadsDir = path.join(os.homedir(), ".local", "share", "miao", "uploads")
  allowedRoots.push(await resolveCanonicalForCheck(uploadsDir))
  for (const pid of grant.projectIDs) {
    if (!pid || pid === "default" || pid === MttyBridge.PROJECT_ID) continue
    if (path.isAbsolute(pid)) {
      allowedRoots.push(await resolveCanonicalForCheck(pid))
    }
  }
  if (allowedRoots.some((root) => isWithinRoot(canonical, root))) return
  // If grant only has non-path sentinel project IDs (e.g. "default"), allow home workspace except sensitive paths
  if (grant.projectIDs.length > 0 && grant.projectIDs.every((pid) => !path.isAbsolute(pid))) {
    return
  }
  throw new ControlAgent.RequestError("forbidden")
}

function resolveBrowsePath(raw: string): string {
  const trimmed = raw.trim()
  if (trimmed === "~") return os.homedir()
  if (trimmed.startsWith("~/") || trimmed.startsWith("~\\")) {
    return path.join(os.homedir(), trimmed.slice(2))
  }
  if (/^[A-Za-z]:$/.test(trimmed)) return `${trimmed}\\`
  return path.resolve(trimmed)
}

function shouldSkipFolder(name: string): boolean {
  if (!name || name === "." || name === "..") return true
  if (process.platform === "win32") {
    const lower = name.toLowerCase()
    if (lower === "$recycle.bin" || lower === "system volume information" || lower === "recovery") {
      return true
    }
  }
  return false
}

function compareFolderNames(a: string, b: string): number {
  const aHidden = a.startsWith(".")
  const bHidden = b.startsWith(".")
  if (aHidden !== bHidden) return aHidden ? 1 : -1
  return a.localeCompare(b, undefined, { numeric: true, sensitivity: "base" })
}

async function countVisibleSubfolders(dirPath: string): Promise<number | undefined> {
  const entries = await readdir(dirPath, { withFileTypes: true }).catch(() => undefined)
  if (!entries) return undefined
  let count = 0
  for (const entry of entries) {
    if (shouldSkipFolder(entry.name)) continue
    if (entry.isDirectory()) {
      count += 1
    } else if (entry.isSymbolicLink()) {
      const info = await stat(path.join(dirPath, entry.name)).catch(() => undefined)
      if (info?.isDirectory()) count += 1
    }
  }
  return count
}

async function listRootEntries(): Promise<BrowseEntry[]> {
  const entries: BrowseEntry[] = []
  const seen = new Set<string>()
  const pushUnique = async (name: string, target: string, kind: "drive" | "home" | "folder") => {
    const key = process.platform === "win32" ? target.toLowerCase() : target
    if (seen.has(key)) return
    const [info, childCount] = await Promise.all([
      stat(target).catch(() => undefined),
      countVisibleSubfolders(target),
    ])
    if ((!info || !info.isDirectory()) && childCount === undefined) return
    seen.add(key)
    entries.push({
      name,
      path: target,
      kind,
      ...(childCount !== undefined ? { childCount } : {}),
    })
  }

  if (process.platform === "win32") {
    const letters = "CDEFGHIJKLMNOPQRSTUVWXYZ".split("")
    await Promise.all(
      letters.map(async (letter) => {
        const root = `${letter}:\\`
        await pushUnique(`${letter}:`, root, "drive")
      }),
    )
    entries.sort((a, b) => a.name.localeCompare(b.name))
    const home = os.homedir()
    if (home) await pushUnique("主目录", home, "home")
    return entries
  }

  const home = os.homedir()
  if (home) await pushUnique("主目录", home, "home")
  await pushUnique("根目录 (/)", "/", "drive")
  const mountRoot = process.platform === "darwin" ? "/Volumes" : "/mnt"
  const mounts = await readdir(mountRoot, { withFileTypes: true }).catch(() => [])
  for (const mount of mounts) {
    if (!mount.isDirectory() || mount.name.startsWith(".")) continue
    await pushUnique(mount.name, path.join(mountRoot, mount.name), "drive")
  }
  return entries
}

function sanitizeUploadName(raw: string): string {
  const base = raw.split(/[\\/]/).filter(Boolean).pop() ?? "attachment.bin"
  const cleaned = base
    .replace(/[<>:"/\\|?*\x00-\x1f]/g, "_")
    .replace(/^\.+/, "")
    .trim()
  return (cleaned || "attachment.bin").slice(0, 180)
}

const VIRTUAL_BRIDGE_IFACE_RE =
  /^(?:lo\d*|docker\d*|br-[0-9a-f]+|veth|virbr|cni|flannel|podman|kube|bridge\d*|vmnet|vboxnet)/i

export function selectLanUploadURLs(
  interfaces: NodeJS.Dict<os.NetworkInterfaceInfo[]>,
  port: number,
  uploadID: string,
): string[] {
  const primary: string[] = []
  const secondary: string[] = []
  for (const [name, entries] of Object.entries(interfaces)) {
    if (!entries || VIRTUAL_BRIDGE_IFACE_RE.test(name)) continue
    for (const entry of entries) {
      if (entry.family !== "IPv4" || entry.internal) continue
      const ip = entry.address
      if (!ip || ip.startsWith("127.") || ip.startsWith("169.254.")) continue
      const url = `http://${ip}:${port}/upload/${uploadID}`
      if (ip.startsWith("192.168.") || ip.startsWith("10.") || /^172\.(1[6-9]|2\d|3[0-1])\./.test(ip)) {
        primary.push(url)
        continue
      }
      secondary.push(url)
    }
  }
  return [...new Set([...primary, ...secondary])]
}

function lanUploadURLs(port: number, uploadID: string): string[] {
  return selectLanUploadURLs(os.networkInterfaces(), port, uploadID)
}

function selectLanDownloadURLs(
  interfaces: NodeJS.Dict<os.NetworkInterfaceInfo[]>,
  port: number,
  downloadID: string,
): string[] {
  return selectLanUploadURLs(interfaces, port, downloadID).map((url) =>
    url.replace(`/upload/${downloadID}`, `/download/${downloadID}`),
  )
}

function normalizeDownloadPath(raw: string): string {
  let cleaned = raw.trim()
  if (cleaned.startsWith("file://")) {
    try {
      const parsed = new URL(cleaned)
      cleaned = decodeURIComponent(parsed.pathname)
      if (process.platform === "win32" && /^\/[A-Za-z]:/.test(cleaned)) {
        cleaned = cleaned.slice(1)
      }
    } catch {
      cleaned = cleaned.replace(/^file:\/\//i, "")
    }
  }
  cleaned = cleaned.replace(/#L\d+(?:-L?\d+)?$/i, "")
  return resolveBrowsePath(cleaned)
}

const MIME_BY_EXT: Readonly<Record<string, string>> = {
  ".png": "image/png",
  ".jpg": "image/jpeg",
  ".jpeg": "image/jpeg",
  ".gif": "image/gif",
  ".webp": "image/webp",
  ".heic": "image/heic",
  ".svg": "image/svg+xml",
  ".pdf": "application/pdf",
  ".mp4": "video/mp4",
  ".mov": "video/quicktime",
  ".webm": "video/webm",
  ".mp3": "audio/mpeg",
  ".m4a": "audio/mp4",
  ".wav": "audio/wav",
  ".zip": "application/zip",
  ".gz": "application/gzip",
  ".tar": "application/x-tar",
  ".json": "application/json",
  ".md": "text/markdown; charset=utf-8",
  ".txt": "text/plain; charset=utf-8",
  ".log": "text/plain; charset=utf-8",
  ".csv": "text/csv; charset=utf-8",
  ".html": "text/html; charset=utf-8",
  ".htm": "text/html; charset=utf-8",
  ".xml": "application/xml; charset=utf-8",
  ".yaml": "text/yaml; charset=utf-8",
  ".yml": "text/yaml; charset=utf-8",
  ".docx": "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
  ".xlsx": "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
  ".pptx": "application/vnd.openxmlformats-officedocument.presentationml.presentation",
  ".ts": "text/plain; charset=utf-8",
  ".tsx": "text/plain; charset=utf-8",
  ".js": "text/plain; charset=utf-8",
  ".py": "text/plain; charset=utf-8",
  ".swift": "text/plain; charset=utf-8",
  ".rs": "text/plain; charset=utf-8",
  ".go": "text/plain; charset=utf-8",
}

function inferMimeType(filePath: string): string {
  const ext = path.extname(filePath).toLowerCase()
  return MIME_BY_EXT[ext] ?? "application/octet-stream"
}

function matchMiaoSessionID(
  pane: MttyBridge.Pane,
  rows: readonly Row[],
  createdSessions?: ReadonlyMap<string, { projectID: string; createdAt: number }>,
): string | undefined {
  if (
    pane.miaoSessionID &&
    (rows.some((row) => String(row.session_id) === pane.miaoSessionID) || createdSessions?.has(pane.miaoSessionID))
  ) {
    return pane.miaoSessionID
  }
  const raw = (pane.rawTitle ?? "").trim()
  if (!raw) return undefined
  const prefix = raw.replace(/[….]+$/, "").trim()
  let best: { id: string; updated: number } | undefined
  for (const row of rows) {
    const title = text(row.title)?.trim()
    if (!title) continue
    if ((raw.length >= 2 && title === raw) || (prefix.length >= 6 && title.startsWith(prefix))) {
      const updated = number(row.updated_at_ms) ?? 0
      if (!best || updated > best.updated) {
        best = { id: String(row.session_id), updated }
      }
    }
  }
  return best?.id
}

function info(row: Row, openInMtty = false, fallbackProjectID?: string) {
  const updated = number(row.updated_at_ms)
  const active = openInMtty || Boolean(text(row.active_run))
  return {
    id: String(row.session_id),
    title: text(row.title) ?? "",
    projectID: text(row.location) ?? fallbackProjectID ?? "",
    active,
    time: {
      ...(updated === undefined ? {} : { created: updated, updated }),
      ...(number(row.archived_at_ms) === undefined ? {} : { archived: row.archived_at_ms }),
      ...(number(row.pinned_at_ms) === undefined ? {} : { pinned: row.pinned_at_ms }),
    },
    ...(text(row.parent_session_id) === undefined ? {} : { parentID: row.parent_session_id }),
  }
}

function messages(snapshot: Row): ControlProjection.Message[] {
  return Array.isArray(snapshot.messages) ? snapshot.messages.filter(isRow).map((message) => message as ControlProjection.Message) : []
}

async function guard<A>(write: boolean, action: () => Promise<A>): Promise<A> {
  try {
    return await action()
  } catch (error) {
    if (error instanceof ControlAgent.RequestError) throw error
    const code = record(error)?.code
    if (typeof code === "string" && ["forbidden", "not_found", "conflict", "expired", "outcome_unknown", "invalid_request"].includes(code))
      throw new ControlAgent.RequestError(code as "forbidden")
    if (write) throw new ControlAgent.RequestError("outcome_unknown")
    throw error
  }
}

function offset(value: unknown) {
  const parsed = typeof value === "string" ? Number.parseInt(value, 10) : typeof value === "number" ? value : 0
  return Number.isSafeInteger(parsed) && parsed >= 0 ? parsed : 0
}

function number(value: unknown) {
  return typeof value === "number" && Number.isFinite(value) ? value : undefined
}

function text(value: unknown) {
  return typeof value === "string" ? value : undefined
}

function catalog(value: unknown): Row[] {
  return Array.isArray(value) ? value.filter(isRow) : []
}

function parseModelCatalog(value: unknown) {
  const rows = catalog(value)
  const seen = new Set<string>()
  const out: Array<{
    id: string
    providerID: string
    name: string
    variants: Array<{ id: string }>
    protocol: string
    model: string
    routeID?: string
  }> = []
  for (const row of rows) {
    const protocol = text(row.protocol)?.trim()
    const model = text(row.model)?.trim()
    if (!protocol || !model) continue
    const routeID = text(row.route_id)?.trim() || undefined
    const modelKey = text(row.model_key)?.trim()
    const providerID =
      (modelKey && modelKey.includes("/") ? modelKey.slice(0, modelKey.indexOf("/")) : undefined) ??
      (routeID && routeID.includes("/") ? routeID.slice(0, routeID.indexOf("/")) : undefined) ??
      protocol
    const id = routeID ?? model
    if (seen.has(id)) continue
    seen.add(id)
    const account = text(row.account)?.trim()
    const name = account && account !== "default" ? `${model} (${account})` : model
    const variants = Array.isArray(row.variants)
      ? row.variants
          .filter((entry): entry is string => typeof entry === "string" && entry.trim().length > 0)
          .slice(0, 256)
          .map((entry) => ({ id: entry.trim() }))
      : []
    out.push({ id, providerID, name, variants, protocol, model, routeID })
  }
  return out
}

function normalizePendingQuestion(row: Row): Row {
  const id = text(row.id) ?? text(row.question_id)
  const nested = record(row.input)
  const nestedQuestions = Array.isArray(nested?.questions) ? nested.questions : undefined
  return {
    ...row,
    ...(row.id === undefined && id ? { id } : {}),
    ...(row.questions === undefined && nestedQuestions ? { questions: nestedQuestions } : {}),
  }
}

function normalizePendingApproval(row: Row): Row {
  const id = text(row.id) ?? text(row.request_id)
  const tool = text(row.action) ?? text(row.tool) ?? "权限请求"
  const input = record(row.input)
  const command = text(input?.command) ?? text(input?.cmd)
  const resource = text(row.resource)
  const existingResources = Array.isArray(row.resources)
    ? row.resources.filter((entry): entry is string => typeof entry === "string" && entry.trim().length > 0)
    : []
  const resources =
    existingResources.length > 0
      ? existingResources
      : [resource, command && command !== resource ? command : undefined].filter(
          (entry): entry is string => Boolean(entry && entry.trim().length > 0),
        )
  return {
    ...row,
    ...(row.id === undefined && id ? { id } : {}),
    ...(row.action === undefined ? { action: tool } : {}),
    ...(row.resources === undefined ? { resources } : {}),
  }
}

function extractTrailingRunFailure(events: ReadonlyArray<Row>): { seq: number; message: string } | undefined {
  const sorted = [...events].sort((a, b) => (number(a.seq) ?? 0) - (number(b.seq) ?? 0))
  let latestFailure: { seq: number; message: string } | undefined
  for (const event of sorted) {
    const kind = text(event.kind) ?? ""
    const seq = number(event.seq) ?? 0
    const data = record(event.data) ?? {}
    if (kind === "run.started" || kind === "input.promoted") {
      latestFailure = undefined
      continue
    }
    if (kind === "message.committed" && text(data.role) === "assistant") {
      latestFailure = undefined
      continue
    }
    if (kind === "run.finished") {
      const reason = text(data.reason) ?? ""
      if (reason === "failed") {
        const message = text(data.message)?.trim() || "电脑端模型调用失败"
        latestFailure = { seq, message }
      } else if (reason === "completed") {
        latestFailure = undefined
      }
      continue
    }
    if (kind === "stop_failure") {
      const message = text(data.message)?.trim()
      if (message) {
        latestFailure = { seq, message }
      }
    }
  }
  return latestFailure
}

function isRow(value: unknown): value is Row {
  return record(value) !== undefined
}

function record(value: unknown): Row | undefined {
  return typeof value === "object" && value !== null && !Array.isArray(value) ? (value as Row) : undefined
}

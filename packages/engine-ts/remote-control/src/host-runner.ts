export * as ControlHostRunner from "./host-runner"

import { chmod, mkdir, readFile, rename, rm, writeFile } from "node:fs/promises"
import path from "node:path"
import { ControlAdmin } from "./admin"
import { ControlAgent } from "./agent"
import { DeviceGrants } from "./grants"
import { ControlHostEngine } from "./host-engine"
import { MttyBridge } from "./mtty-bridge"
import { ControlPairing } from "./pairing"
import { PushSender } from "./push-sender"

export type Configuration = {
  readonly hubURL: string
  readonly hostToken: string
  readonly grantFile: string
  readonly accountID?: string
  readonly name?: string
  readonly publishAll?: boolean
  readonly allowLoopbackHTTP?: boolean
  readonly sessionIDs?: ReadonlyArray<string>
}

export async function readConfiguration(filename: string): Promise<Configuration> {
  const raw: unknown = JSON.parse(await readFile(filename, "utf8"))
  if (typeof raw !== "object" || raw === null || Array.isArray(raw)) throw new Error("Invalid Remote Control configuration")
  const value = raw as Record<string, unknown>
  if (typeof value.hubURL !== "string" || typeof value.hostToken !== "string")
    throw new Error("Remote Control configuration needs hubURL and hostToken")
  const grant = typeof value.grantFile === "string" && value.grantFile ? value.grantFile : "devices.json"
  return {
    hubURL: value.hubURL,
    hostToken: value.hostToken,
    grantFile: path.resolve(path.dirname(filename), grant),
    ...(typeof value.accountID === "string" ? { accountID: value.accountID } : {}),
    ...(typeof value.name === "string" ? { name: value.name } : {}),
    ...(typeof value.publishAll === "boolean" ? { publishAll: value.publishAll } : {}),
    ...(typeof value.allowLoopbackHTTP === "boolean" ? { allowLoopbackHTTP: value.allowLoopbackHTTP } : {}),
    ...(Array.isArray(value.sessionIDs)
      ? { sessionIDs: value.sessionIDs.filter((id): id is string => typeof id === "string") }
      : {}),
  }
}

export type Options = {
  readonly engine: ControlHostEngine.Engine
  readonly hubURL: string
  readonly hostToken: string
  readonly runtimeID: string
  readonly grantFile: string
  readonly accountID?: string
  readonly publishAll?: boolean
  readonly allowLoopbackHTTP?: boolean
  readonly commands?: ControlHostEngine.Options["commands"]
  /** Sessions this Runtime publishes; the RPC can see nothing else unless `publishAll` is set. */
  readonly sessionIDs?: ReadonlyArray<string>
  readonly push?: boolean
  /** Engine database path; its presence enables the private administration surface. */
  readonly storage?: string
  /** Optional mtty terminal bridge; defaults to live auto-discovery when `publishAll` is set. */
  readonly mtty?: MttyBridge.Client | false
  /** When true (MiaoDesktop host), disable mtty panes and expose actual Desktop sessions as active. */
  readonly desktopMode?: boolean
}

export type Runner = {
  readonly hostID: string
  readonly runtimeID: string
  readonly connected: () => boolean
  readonly publish: (sessionID: string) => void
  readonly unpublish: (sessionID: string) => void
  readonly status: () => {
    enabled: boolean
    connected: boolean
    hostID: string
    runtimeID: string
    sessionIDs: string[]
  }
  readonly admin?: { url: string; file: string }
  readonly stop: () => Promise<void>
}

/** Serve one Runtime's published Sessions to its approved devices. */
export async function start(options: Options): Promise<Runner> {
  const grants = await DeviceGrants.load(options.grantFile)
  const published = new Set(options.sessionIDs ?? [])
  const publishAll = options.publishAll === true
  const desktopMode = options.desktopMode === true
  const mtty =
    desktopMode || options.mtty === false ? undefined : options.mtty ?? (publishAll ? MttyBridge.make() : undefined)
  const visible = (sessionID: string) => publishAll || published.has(sessionID)
  const catalogRows = async () => {
    const rows = await options.engine.command("session_catalog")
    if (!Array.isArray(rows)) return []
    return rows.filter(
      (entry): entry is Record<string, unknown> => typeof entry === "object" && entry !== null,
    )
  }
  const createdProjects = new Map<string, string>()
  const projectForSession = async (sessionID: string) => {
    if (mtty && MttyBridge.isSessionID(sessionID)) return MttyBridge.PROJECT_ID
    const known = createdProjects.get(sessionID)
    if (known) return known
    const rows = await catalogRows()
    const row = rows.find((entry) => entry.session_id === sessionID)
    if (typeof row?.location === "string" && row.location.length > 0) return row.location
    if (row) return "default"
    return undefined
  }
  const state = { stopped: false }
  const pairing = ControlPairing.make({
    grants,
    target: { hostID: grants.hostID, runtimeID: options.runtimeID },
    hubURL: options.hubURL,
  })
  const methods = ControlHostEngine.methods(options.engine, {
    commands: options.commands,
    visible,
    mtty,
    desktopMode,
    runtimeID: options.runtimeID,
    onSessionCreated: (sessionID, projectID) => {
      published.add(sessionID)
      createdProjects.set(sessionID, projectID)
    },
  })
  const agent = ControlAgent.connect({
    hubURL: options.hubURL,
    hostToken: options.hostToken,
    runtimeID: options.runtimeID,
    grants,
    methods,
    pairing,
    accountID: options.accountID,
    allowLoopbackHTTP: options.allowLoopbackHTTP,
    sessionEnabled: visible,
    projectForSession,
    accountScope: async () => {
      if (publishAll) {
        const rows = await catalogRows()
        const sessionIDs = [
          ...new Set([
            ...rows
              .map((row) => row.session_id)
              .filter((id): id is string => typeof id === "string" && id.length > 0),
            ...createdProjects.keys(),
          ]),
        ]
        const projectSet = new Set([
          ...rows
            .map((row) => row.location)
            .filter((projectID): projectID is string => typeof projectID === "string" && projectID.length > 0),
          ...createdProjects.values(),
        ])
        const projectList = await options.engine.command("project_list").catch(() => undefined)
        if (Array.isArray(projectList)) {
          for (const item of projectList) {
            if (typeof item === "object" && item !== null && "id" in item && typeof item.id === "string" && item.id) {
              projectSet.add(item.id)
            }
          }
        }
        if (mtty) {
          projectSet.add(MttyBridge.PROJECT_ID)
          const panes = await mtty.listPanes().catch(() => [])
          for (const pane of panes) sessionIDs.push(pane.sessionID)
        }
        if (desktopMode || (projectSet.size === 0 && sessionIDs.length === 0)) {
          projectSet.add("default")
        }
        return { projectIDs: [...projectSet], sessionIDs }
      }
      const sessionIDs = [...published]
      const projectIDs = [
        ...new Set(
          (await Promise.all(sessionIDs.map((sessionID) => projectForSession(sessionID)))).filter(
            (projectID): projectID is string => typeof projectID === "string",
          ),
        ),
      ]
      return { projectIDs, sessionIDs }
    },
  })
  const push = options.push
    ? PushSender.make({
        hubURL: options.hubURL,
        hostToken: options.hostToken,
        runtimeID: options.runtimeID,
        grants,
        connected: () => agent.connected(),
        projectForSession: (sessionID) => projectForSession(sessionID),
        sessionEnabled: visible,
        allowLoopbackHTTP: options.allowLoopbackHTTP,
      })
    : undefined
  const admin = options.storage
    ? await (async () => {
        const admin = ControlAdmin.listen({
          runtimeID: options.runtimeID,
          hostID: grants.hostID,
          hostPublicKey: grants.identity.publicKey,
          hubURL: options.hubURL,
          accountID: options.accountID,
          sessionIDs: () => [...published],
          connected: () => !state.stopped && agent.connected(),
          enabled: () => !state.stopped,
          pairing,
          grants,
          revoke: (grantID, version) => agent.revoke(grantID, version),
        })
        const file = `${options.storage}.remote-host-${options.runtimeID}.json`
        await mkdir(path.dirname(file), { recursive: true })
        const temporary = `${file}.${process.pid}.tmp`
        await writeFile(
          temporary,
          JSON.stringify({
            version: 1,
            url: admin.url,
            token: admin.token,
            runtimeID: options.runtimeID,
            hostID: grants.hostID,
          }) + "\n",
          { mode: 0o600 },
        )
        await chmod(temporary, 0o600)
        await rename(temporary, file)
        return { url: admin.url, file, stop: admin.stop }
      })()
    : undefined
  return {
    hostID: grants.hostID,
    runtimeID: options.runtimeID,
    connected: () => !state.stopped && agent.connected(),
    publish: (sessionID) => {
      published.add(sessionID)
    },
    unpublish: (sessionID) => {
      published.delete(sessionID)
    },
    status: () => ({
      enabled: !state.stopped,
      connected: !state.stopped && agent.connected(),
      hostID: grants.hostID,
      runtimeID: options.runtimeID,
      sessionIDs: [...published],
    }),
    ...(admin ? { admin: { url: admin.url, file: admin.file } } : {}),
    stop: async () => {
      if (state.stopped) return
      state.stopped = true
      if (admin) {
        await admin.stop()
        await rm(admin.file, { force: true })
      }
      agent.stop()
      await Promise.all([pairing.stop(), push?.stop(), ControlHostEngine.stop(methods)])
    },
  }
}

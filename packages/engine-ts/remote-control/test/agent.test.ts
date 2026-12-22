import { afterEach, describe, expect, test } from "bun:test"
import { mkdtemp, rm } from "node:fs/promises"
import os from "node:os"
import path from "node:path"
import { ControlAgent } from "../src/agent"
import { DeviceGrants } from "../src/grants"
import { ControlHub } from "../src/hub"
import { SecureChannel } from "../src/secure-channel"
import { BrowserChannel } from "../src/browser-channel"
import { RemoteRPC } from "../src/remote-rpc"
import { DeviceRoster } from "../src/device-roster"
import { ControlPairing } from "../src/pairing"

const cleanup: Array<() => void | Promise<void>> = []
afterEach(async () => {
  for (const close of cleanup.splice(0).reverse()) await close()
})

async function fixture(
  methods: ControlAgent.Options["methods"],
  permissions: ReadonlyArray<DeviceGrants.Permission> = ["read", "prompt"],
  projectForSession: ControlAgent.Options["projectForSession"] = async (id) =>
    id === "session-one" ? "project-one" : "project-other",
  sessionEnabled?: ControlAgent.Options["sessionEnabled"],
) {
  const directory = await mkdtemp(path.join(os.tmpdir(), "miao-agent-"))
  cleanup.push(() => rm(directory, { recursive: true, force: true }))
  const grants = await DeviceGrants.load(path.join(directory, "devices.json"))
  const device = await SecureChannel.createIdentity()
  const grant = await grants.approve({
    publicKey: device.publicKey,
    label: "phone",
    permissions,
    projectIDs: ["project-one"],
    sessionIDs: [],
    expiresAt: Date.now() + 60_000,
  })
  const token = "test-agent-credential-0000000000000000000000000000"
  const runtimeID = crypto.randomUUID()
  const hub = ControlHub.listen({ hosts: new Map([[grants.hostID, token]]), port: 0 })
  cleanup.push(() => hub.stop())
  const base = `http://127.0.0.1:${hub.port}`
  const pairing = ControlPairing.make({ grants, target: { hostID: grants.hostID, runtimeID }, hubURL: base })
  cleanup.push(() => pairing.stop())
  const agent = ControlAgent.connect({
    hubURL: base,
    hostToken: token,
    runtimeID,
    grants,
    methods,
    accountID: "account_roster_fixture_001",
    sessionEnabled,
    projectForSession,
    allowLoopbackHTTP: true,
    pairing,
  })
  cleanup.push(() => agent.stop())
  const deadline = Date.now() + 2000
  while (!agent.connected() && Date.now() < deadline) await Bun.sleep(5)
  expect(agent.connected()).toBe(true)
  return { base, agent, grants, device, grant, runtimeID, pairing }
}

async function socket(base: string, hostID: string) {
  const ws = new WebSocket(`${base.replace("http:", "ws:")}/v1/client?hostID=${hostID}`)
  cleanup.push(() => ws.close())
  const queue: string[] = []
  const waiting: Array<(message: string) => void> = []
  ws.addEventListener("message", (event) => {
    const next = waiting.shift()
    if (next) next(String(event.data))
    else queue.push(String(event.data))
  })
  await new Promise<void>((resolve, reject) => {
    ws.addEventListener("open", () => resolve(), { once: true })
    ws.addEventListener("error", () => reject(new Error("WebSocket failed")), { once: true })
  })
  const receive = () =>
    queue.length
      ? Promise.resolve(queue.shift()!)
      : new Promise<string>((resolve, reject) => {
          const timer = setTimeout(() => reject(new Error("Agent response timeout")), 3000)
          waiting.push((message) => {
            clearTimeout(timer)
            resolve(message)
          })
        })
  return { ws, receive }
}

async function client(f: Awaited<ReturnType<typeof fixture>>) {
  const transport = await socket(f.base, f.grants.hostID)
  const pending = await SecureChannel.startClient(f.device, { hostID: f.grants.hostID, runtimeID: f.runtimeID })
  transport.ws.send(Buffer.from(JSON.stringify(pending.hello)).toString("base64url"))
  const accepted = await pending.finish(
    JSON.parse(Buffer.from(await transport.receive(), "base64url").toString()),
    f.grants.identity.publicKey,
  )
  const request = (extra: Partial<ControlAgent.Request> = {}): ControlAgent.Request => ({
    version: 1,
    requestID: crypto.randomUUID(),
    hostID: f.grants.hostID,
    runtimeID: f.runtimeID,
    grantID: f.grant.id,
    grantVersion: f.grant.version,
    method: "session.get",
    sessionID: "session-one",
    payload: {},
    ...extra,
  })
  const send = async (input: unknown) =>
    transport.ws.send(await accepted.channel.seal(new TextEncoder().encode(JSON.stringify(input))))
  const receive = async (): Promise<Record<string, unknown>> =>
    JSON.parse(new TextDecoder().decode(await accepted.channel.open(await transport.receive())))
  return { ...transport, request, send, receive }
}
function closed(ws: WebSocket) {
  return new Promise<CloseEvent>((resolve) => ws.addEventListener("close", resolve, { once: true }))
}

describe("account session access without pairing", () => {
  test("a fresh signed-in device can read only published sessions and loses access when sharing stops", async () => {
    const directory = await mkdtemp(path.join(os.tmpdir(), "miao-account-agent-"))
    cleanup.push(() => rm(directory, { recursive: true, force: true }))
    const grants = await DeviceGrants.load(path.join(directory, "devices.json"))
    const runtimeID = crypto.randomUUID()
    const accountID = "account_remote_owner_001"
    const published = new Set(["session-one"])
    const hub = ControlHub.listen({
      port: 0,
      access: {
        fetch: async () => undefined,
        host: async () => ({ accountID, valid: () => true }),
        client: async (request) =>
          request.headers.get("authorization") === "Bearer signed-in-owner"
            ? { accountID, valid: () => true }
            : { accountID: "account_other_owner_001", valid: () => true },
      },
    })
    cleanup.push(() => hub.stop())
    const base = `http://127.0.0.1:${hub.port}`
    const agent = ControlAgent.connect({
      hubURL: base,
      hostToken: "test-host-credential-000000000000000000",
      runtimeID,
      grants,
      accountID,
      allowLoopbackHTTP: true,
      accountScope: async () => ({ projectIDs: ["project-one"], sessionIDs: [...published] }),
      sessionEnabled: (id) => published.has(id),
      projectForSession: async () => "project-one",
      methods: { "session.get": async () => ({ title: "shared session" }) },
    })
    cleanup.push(() => agent.stop())
    const deadline = Date.now() + 2000
    while (!agent.connected() && Date.now() < deadline) await Bun.sleep(5)
    expect(agent.connected()).toBe(true)
    const device = await SecureChannel.createIdentity()
    expect(grants.active(device.publicKey)).toHaveLength(0)
    expect(grants.accountTrust()).toBeUndefined()
    const transport = await socketWithAccount(base, grants.hostID, "signed-in-owner")
    const pending = await SecureChannel.startClient(device, { hostID: grants.hostID, runtimeID })
    transport.ws.send(
      Buffer.from(JSON.stringify({ version: 1, type: "accountClaim", accountID, hello: pending.hello })).toString(
        "base64url",
      ),
    )
    const accepted = await pending.finish(
      JSON.parse(Buffer.from(await transport.receive(), "base64url").toString()),
      grants.identity.publicKey,
    )
    const approval = JSON.parse(new TextDecoder().decode(await accepted.channel.open(await transport.receive())))
    expect(approval.status).toBe("approved")
    expect(approval.grant.permissions).toContain("session.create")
    expect(approval.grant.permissions).toContain("session.delete")
    expect(grants.active(device.publicKey)).toHaveLength(0)
    const request = async (sessionID: string) => {
      transport.ws.send(
        await accepted.channel.seal(
          new TextEncoder().encode(
            JSON.stringify({
              version: 1,
              requestID: crypto.randomUUID(),
              hostID: grants.hostID,
              runtimeID,
              grantID: approval.grant.id,
              grantVersion: approval.grant.version,
              method: "session.get",
              sessionID,
              payload: {},
            }),
          ),
        ),
      )
      return JSON.parse(new TextDecoder().decode(await accepted.channel.open(await transport.receive())))
    }
    expect(await request("session-one")).toMatchObject({ type: "result", data: { title: "shared session" } })
    expect(await request("session-private")).toMatchObject({ type: "error", code: "forbidden" })
    published.add("session-new")
    expect(await request("session-new")).toMatchObject({ type: "result", data: { title: "shared session" } })
    published.delete("session-one")
    expect(await request("session-one")).toMatchObject({ type: "error", code: "forbidden" })

    const forged = await socketWithAccount(base, grants.hostID, "signed-in-owner")
    const forgedClosed = closed(forged.ws)
    forged.ws.send(
      Buffer.from(
        JSON.stringify({ version: 1, type: "accountClaim", accountID: "account_another_0001", hello: pending.hello }),
      ).toString("base64url"),
    )
    await forgedClosed
    await expect(socketWithAccount(base, grants.hostID, "other-account")).rejects.toBeDefined()
  })

  test("a client-supplied account ID on a legacy relay is not authentication", async () => {
    const f = await fixture({})
    const device = await SecureChannel.createIdentity()
    const transport = await socket(f.base, f.grants.hostID)
    const done = closed(transport.ws)
    const pending = await SecureChannel.startClient(device, { hostID: f.grants.hostID, runtimeID: f.runtimeID })
    transport.ws.send(
      Buffer.from(
        JSON.stringify({
          version: 1,
          type: "accountClaim",
          accountID: "account_roster_fixture_001",
          hello: pending.hello,
        }),
      ).toString("base64url"),
    )
    await done
    expect(f.grants.active(device.publicKey)).toHaveLength(0)
  })
})

async function socketWithAccount(base: string, hostID: string, token: string) {
  const ws = new WebSocket(`${base.replace("http:", "ws:")}/v1/client?hostID=${hostID}`, {
    headers: { authorization: `Bearer ${token}` },
  })
  cleanup.push(() => ws.close())
  const queue: string[] = []
  const waiting: Array<(message: string) => void> = []
  ws.addEventListener("message", (event) => {
    const next = waiting.shift()
    if (next) next(String(event.data))
    else queue.push(String(event.data))
  })
  await new Promise<void>((resolve, reject) => {
    ws.addEventListener("open", () => resolve(), { once: true })
    ws.addEventListener("error", reject, { once: true })
  })
  return {
    ws,
    receive: () =>
      queue.length ? Promise.resolve(queue.shift()!) : new Promise<string>((resolve) => waiting.push(resolve)),
  }
}

describe("outbound authorized encrypted Agent", () => {
  test("local publication gates existing project grants and pending encrypted replies", async () => {
    const visible = new Set<string>()
    let release!: () => void
    let entered!: () => void
    const started = new Promise<void>((resolve) => {
      entered = resolve
    })
    const blocked = new Promise<void>((resolve) => {
      release = resolve
    })
    let calls = 0
    const f = await fixture(
      {
        "session.get": async () => {
          calls++
          entered()
          await blocked
          return { title: "must remain local" }
        },
      },
      ["read"],
      async () => "project-one",
      (id) => visible.has(id),
    )
    const peer = await client(f)
    await peer.send(peer.request())
    expect(await peer.receive()).toMatchObject({ type: "error", code: "forbidden" })
    expect(calls).toBe(0)
    visible.add("session-one")
    await peer.send(peer.request())
    await started
    visible.delete("session-one")
    release()
    expect(await peer.receive()).toMatchObject({ type: "error", code: "forbidden" })
    visible.add("session-one")
    await peer.send(peer.request())
    expect(await peer.receive()).toMatchObject({ type: "result", data: { title: "must remain local" } })
    expect(calls).toBe(2)
  })
  test("selection changes require their own capability, operation IDs and session scope", async () => {
    const calls: ControlAgent.Request[] = []
    const handler: ControlAgent.Handler = async (request) => {
      calls.push(request)
      return { status: "completed" }
    }
    const methods = { "session.switchAgent": handler, "session.switchModel": handler }
    const promptOnly = await fixture(methods, ["read", "prompt"])
    const denied = await client(promptOnly)
    for (const method of ["session.switchAgent", "session.switchModel"] as const) {
      await denied.send(denied.request({ method, operationID: crypto.randomUUID() }))
      expect(await denied.receive()).toMatchObject({ type: "error", code: "forbidden" })
    }
    const selectable = await fixture(methods, ["read", "session.selection"])
    const peer = await client(selectable)
    for (const method of ["session.switchAgent", "session.switchModel"] as const) {
      await peer.send(peer.request({ method }))
      expect(await peer.receive()).toMatchObject({ type: "error", code: "forbidden" })
      await peer.send(peer.request({ method, sessionID: "another-session", operationID: crypto.randomUUID() }))
      expect(await peer.receive()).toMatchObject({ type: "error", code: "forbidden" })
      await peer.send(
        peer.request({
          method,
          operationID: crypto.randomUUID(),
          payload:
            method === "session.switchAgent"
              ? { agent: "build" }
              : { model: { providerID: "fixture", id: "model", variant: "reasoning" } },
        }),
      )
      expect(await peer.receive()).toMatchObject({ type: "result", data: { status: "completed" } })
    }
    expect(calls.map((call) => call.method)).toEqual(["session.switchAgent", "session.switchModel"])
  })
  test("provider configuration needs its own capability, an operation ID and no session scope", async () => {
    const calls: ControlAgent.Request[] = []
    const handler: ControlAgent.Handler = async (request) => {
      calls.push(request)
      return { status: "completed" }
    }
    const methods = {
      "provider.list": handler,
      "provider.connectKey": handler,
      "provider.disconnect": handler,
      "model.default": handler,
    }
    const readOnly = await fixture(methods, ["read"])
    const reader = await client(readOnly)
    await reader.send(reader.request({ method: "provider.list", sessionID: undefined }))
    expect(await reader.receive()).toMatchObject({ type: "result", data: { status: "completed" } })
    for (const method of ["provider.connectKey", "provider.disconnect", "model.default"] as const) {
      await reader.send(reader.request({ method, sessionID: undefined, operationID: crypto.randomUUID() }))
      expect(await reader.receive()).toMatchObject({ type: "error", code: "forbidden" })
    }

    const configurable = await fixture(methods, ["read", "provider.configure"])
    const owner = await client(configurable)
    for (const method of ["provider.connectKey", "provider.disconnect", "model.default"] as const) {
      await owner.send(owner.request({ method, sessionID: undefined }))
      expect(await owner.receive()).toMatchObject({ type: "error", code: "forbidden" })
      await owner.send(owner.request({ method, sessionID: undefined, operationID: crypto.randomUUID() }))
      expect(await owner.receive()).toMatchObject({ type: "result", data: { status: "completed" } })
    }
    expect(calls.map((call) => call.method)).toEqual([
      "provider.list",
      "provider.connectKey",
      "provider.disconnect",
      "model.default",
    ])
  })
  test("pinning and deleting need their own capabilities and session scope", async () => {
    const calls: ControlAgent.Request[] = []
    const handler: ControlAgent.Handler = async (request) => {
      calls.push(request)
      return { status: "completed" }
    }
    const methods = { "session.pin": handler, "session.remove": handler, "session.archive": handler }
    const readOnly = await client(await fixture(methods, ["read"]))
    for (const method of ["session.pin", "session.remove"] as const) {
      await readOnly.send(readOnly.request({ method, operationID: crypto.randomUUID() }))
      expect(await readOnly.receive()).toMatchObject({ type: "error", code: "forbidden" })
    }

    // A rename grant may pin, but pinning must not imply deletion.
    const pinner = await client(await fixture(methods, ["read", "session.rename"]))
    await pinner.send(
      pinner.request({ method: "session.pin", operationID: crypto.randomUUID(), payload: { pinned: true } }),
    )
    expect(await pinner.receive()).toMatchObject({ type: "result", data: { status: "completed" } })
    await pinner.send(
      pinner.request({ method: "session.archive", operationID: crypto.randomUUID(), payload: { archived: true } }),
    )
    expect(await pinner.receive()).toMatchObject({ type: "result", data: { status: "completed" } })
    await pinner.send(pinner.request({ method: "session.remove", operationID: crypto.randomUUID() }))
    expect(await pinner.receive()).toMatchObject({ type: "error", code: "forbidden" })

    const deleter = await client(await fixture(methods, ["read", "session.delete"]))
    await deleter.send(deleter.request({ method: "session.remove", operationID: crypto.randomUUID() }))
    expect(await deleter.receive()).toMatchObject({ type: "result", data: { status: "completed" } })
    // Deletion must not imply provider configuration either.
    await deleter.send(
      deleter.request({ method: "provider.connectKey", sessionID: undefined, operationID: crypto.randomUUID() }),
    )
    expect(await deleter.receive()).toMatchObject({ type: "error", code: "forbidden" })
    expect(calls.map((call) => call.method)).toEqual(["session.pin", "session.archive", "session.remove"])
  })
  test("allows fs.list and session.command without operationID while still enforcing permissions", async () => {
    const calls: ControlAgent.Request[] = []
    const handler: ControlAgent.Handler = async (request) => {
      calls.push(request)
      return { status: "completed", entries: [] }
    }
    const methods = { "fs.list": handler, "session.command": handler }
    const readOnly = await client(await fixture(methods, ["read"]))
    await readOnly.send(readOnly.request({ method: "fs.list", sessionID: undefined, payload: { path: "" } }))
    expect(await readOnly.receive()).toMatchObject({ type: "error", code: "forbidden" })
    await readOnly.send(readOnly.request({ method: "session.command", payload: { command: "/usage" } }))
    expect(await readOnly.receive()).toMatchObject({ type: "error", code: "forbidden" })

    const creator = await client(await fixture(methods, ["read", "session.create", "prompt"]))
    await creator.send(creator.request({ method: "fs.list", sessionID: undefined, payload: { path: "" } }))
    expect(await creator.receive()).toMatchObject({ type: "result", data: { status: "completed" } })
    await creator.send(
      creator.request({
        method: "fs.list",
        sessionID: undefined,
        operationID: crypto.randomUUID(),
        payload: { path: "" },
      }),
    )
    expect(await creator.receive()).toMatchObject({ type: "result", data: { status: "completed" } })
    await creator.send(creator.request({ method: "session.command", payload: { command: "/usage" } }))
    expect(await creator.receive()).toMatchObject({ type: "result", data: { status: "completed" } })
    expect(calls.map((call) => call.method)).toEqual(["fs.list", "fs.list", "session.command"])
  })
  test("routes approved requests through real Hub and rejects out-of-scope or stale Runtime targets", async () => {
    const calls: ControlAgent.Request[] = []
    const f = await fixture({
      "session.get": async (request) => {
        calls.push(request)
        return { title: "private session" }
      },
    })
    const peer = await client(f)
    const request = peer.request()
    await peer.send(request)
    expect(await peer.receive()).toEqual({
      version: 1,
      type: "result",
      requestID: request.requestID,
      data: { title: "private session" },
    })
    await peer.send(peer.request({ sessionID: "another-session" }))
    expect(await peer.receive()).toMatchObject({ type: "error", code: "forbidden" })
    await peer.send(peer.request({ runtimeID: crypto.randomUUID() }))
    expect(await peer.receive()).toMatchObject({ type: "error", code: "forbidden" })
    expect(calls).toHaveLength(1)
  })

  test("read-only grants cannot submit prompts and write operations need stable IDs", async () => {
    const calls: ControlAgent.Request[] = []
    const methods = {
      "session.prompt": async (request: ControlAgent.Request) => {
        calls.push(request)
        return { accepted: true }
      },
    }
    const readOnly = await fixture(methods, ["read"])
    const first = await client(readOnly)
    await first.send(first.request({ method: "session.prompt", operationID: crypto.randomUUID() }))
    expect(await first.receive()).toMatchObject({ type: "error", code: "forbidden" })
    const writable = await fixture(methods)
    const second = await client(writable)
    await second.send(second.request({ method: "session.prompt" }))
    expect(await second.receive()).toMatchObject({ type: "error", code: "forbidden" })
    const operationID = crypto.randomUUID()
    await second.send(second.request({ method: "session.prompt", operationID }))
    expect(await second.receive()).toMatchObject({ type: "result", data: { accepted: true } })
    expect(calls.map((request) => request.operationID)).toEqual([operationID])
  })

  test("unknown device keys and arbitrary administrative HTTP routes never reach handlers", async () => {
    const f = await fixture({
      "session.get": async () => {
        throw new Error("must not run")
      },
    })
    const unknown = await socket(f.base, f.grants.hostID)
    const hello = await SecureChannel.startClient(await SecureChannel.createIdentity(), {
      hostID: f.grants.hostID,
      runtimeID: f.runtimeID,
    })
    const rejected = closed(unknown.ws)
    unknown.ws.send(Buffer.from(JSON.stringify(hello.hello)).toString("base64url"))
    expect((await rejected).code).toBe(1008)
    const peer = await client(f)
    const denied = closed(peer.ws)
    await peer.send({ ...peer.request(), method: "runtime.stop" })
    expect((await denied).code).toBe(1008)
  })

  test("revocation closes live channels and discards requests waiting on scope lookup", async () => {
    const entered = Promise.withResolvers<void>()
    const release = Promise.withResolvers<void>()
    const calls: ControlAgent.Request[] = []
    const f = await fixture(
      {
        "session.prompt": async (request) => {
          calls.push(request)
          return {}
        },
      },
      ["read", "prompt"],
      async () => {
        entered.resolve()
        await release.promise
        return "project-one"
      },
    )
    const peer = await client(f)
    await peer.send(peer.request({ method: "session.prompt", operationID: crypto.randomUUID() }))
    await entered.promise
    const disconnected = closed(peer.ws)
    await f.agent.revoke(f.grant.id, f.grant.version)
    release.resolve()
    expect((await disconnected).code).toBe(1008)
    await Bun.sleep(10)
    expect(calls).toEqual([])
  })

  test("large results use ordered encrypted chunks without truncating session history", async () => {
    const text = "history ".repeat(40_000)
    const f = await fixture({ "session.history": async () => ({ text }) })
    const peer = await client(f)
    const request = peer.request({ method: "session.history" })
    await peer.send(request)
    const first = await peer.receive()
    expect(first).toMatchObject({ type: "chunk", index: 0 })
    const chunks = [Buffer.from(String(first.payload), "base64url")]
    for (const index of Array.from({ length: Number(first.total) - 1 }, (_, index) => index + 1)) {
      const chunk = await peer.receive()
      expect(chunk).toMatchObject({ type: "chunk", transferID: first.transferID, total: first.total, index })
      chunks.push(Buffer.from(String(chunk.payload), "base64url"))
    }
    expect(JSON.parse(Buffer.concat(chunks).toString())).toEqual({
      version: 1,
      type: "result",
      requestID: request.requestID,
      data: { text },
    })
  })

  test("bounds queued requests while a handler is awaiting an authoritative response", async () => {
    const entered = Promise.withResolvers<void>()
    const release = Promise.withResolvers<void>()
    cleanup.push(() => release.resolve())
    const calls: string[] = []
    const f = await fixture({
      "session.get": async (request, context) => {
        calls.push(request.requestID)
        entered.resolve()
        await release.promise
        context.authorize()
        return {}
      },
    })
    const peer = await client(f)
    const disconnected = closed(peer.ws)
    await peer.send(peer.request())
    await entered.promise
    for (const _ of Array.from({ length: 33 })) await peer.send(peer.request())
    expect((await disconnected).code).toBe(1008)
    release.resolve()
    await Bun.sleep(10)
    expect(calls).toHaveLength(1)
  })

  test("rejects cleartext internet endpoints before starting a connection", async () => {
    const f = await fixture({})
    expect(() =>
      ControlAgent.connect({
        hubURL: "http://example.com",
        hostToken: "x".repeat(40),
        runtimeID: f.runtimeID,
        grants: f.grants,
        methods: {},
        projectForSession: async () => undefined,
      }),
    ).toThrow("HTTPS")
  })
})

test("provisional encrypted pairing through the Hub requires local approval before business access", async () => {
  const f = await fixture({ "session.get": async () => ({ title: "approved Session" }) })
  const device = await SecureChannel.createIdentity()
  const invitation = f.pairing.issue({
    permissions: ["read"],
    sessionIDs: ["session-one"],
    projectIDs: [],
    expiresAt: Date.now() + 60000,
  })
  const transport = await socket(f.base, f.grants.hostID)
  const pending = await SecureChannel.startClient(device, { hostID: f.grants.hostID, runtimeID: f.runtimeID })
  transport.ws.send(
    Buffer.from(
      JSON.stringify({
        pairingID: invitation.pairingID,
        label: "phone",
        hello: pending.hello,
        proof: ControlPairing.proof(invitation, "phone", pending.hello),
      }),
    ).toString("base64url"),
  )
  const accepted = await pending.finish(
    JSON.parse(Buffer.from(await transport.receive(), "base64url").toString()),
    invitation.hostPublicKey,
  )
  expect(JSON.parse(new TextDecoder().decode(await accepted.channel.open(await transport.receive())))).toMatchObject({
    type: "pairing",
    status: "pending",
  })
  expect(f.grants.active(device.publicKey)).toEqual([])
  const grant = await f.pairing.approve(invitation.pairingID, device.publicKey)
  expect(JSON.parse(new TextDecoder().decode(await accepted.channel.open(await transport.receive())))).toMatchObject({
    type: "pairing",
    status: "approved",
    grant: { id: grant.id },
  })
  transport.ws.send(
    await accepted.channel.seal(
      new TextEncoder().encode(
        JSON.stringify({
          version: 1,
          requestID: crypto.randomUUID(),
          hostID: f.grants.hostID,
          runtimeID: f.runtimeID,
          grantID: grant.id,
          grantVersion: grant.version,
          method: "session.get",
          sessionID: "session-one",
          payload: {},
        }),
      ),
    ),
  )
  expect(JSON.parse(new TextDecoder().decode(await accepted.channel.open(await transport.receive())))).toMatchObject({
    type: "result",
    data: { title: "approved Session" },
  })
})

test("business frames sent during pairing close the provisional channel without issuing a grant", async () => {
  const f = await fixture({
    "session.get": async () => {
      throw new Error("Must not dispatch")
    },
  })
  const device = await SecureChannel.createIdentity()
  const invitation = f.pairing.issue({
    permissions: ["read"],
    sessionIDs: ["session-one"],
    projectIDs: [],
    expiresAt: Date.now() + 60000,
  })
  const transport = await socket(f.base, f.grants.hostID)
  const pending = await SecureChannel.startClient(device, { hostID: f.grants.hostID, runtimeID: f.runtimeID })
  transport.ws.send(
    Buffer.from(
      JSON.stringify({
        pairingID: invitation.pairingID,
        label: "phone",
        hello: pending.hello,
        proof: ControlPairing.proof(invitation, "phone", pending.hello),
      }),
    ).toString("base64url"),
  )
  const accepted = await pending.finish(
    JSON.parse(Buffer.from(await transport.receive(), "base64url").toString()),
    invitation.hostPublicKey,
  )
  await accepted.channel.open(await transport.receive())
  const disconnect = closed(transport.ws)
  transport.ws.send(await accepted.channel.seal(new TextEncoder().encode("unapproved request")))
  expect((await disconnect).code).toBe(1008)
  expect(f.grants.active(device.publicKey)).toEqual([])
  expect(f.pairing.list()).toEqual([])
})

async function rosterClient(
  f: Awaited<ReturnType<typeof fixture>>,
  device: SecureChannel.Identity,
  roster?: DeviceRoster.Signed,
  change?: (hello: SecureChannel.ClientHello) => unknown,
) {
  const transport = await socket(f.base, f.grants.hostID)
  const pending = await SecureChannel.startClient(device, { hostID: f.grants.hostID, runtimeID: f.runtimeID })
  transport.ws.send(
    Buffer.from(
      JSON.stringify({
        version: 1,
        type: "rosterClaim",
        accountID: "account_roster_fixture_001",
        hello: change ? change(pending.hello) : pending.hello,
        ...(roster ? { roster } : {}),
      }),
    ).toString("base64url"),
  )
  return { transport, pending }
}

test("roster admission verifies possession before mutation, admits signed members and keeps reconnect leases stable", async () => {
  const f = await fixture({ "session.get": async () => ({ title: "Authorized" }) })
  await f.grants.bindAccount({
    hubURL: f.base,
    accountID: "account_roster_fixture_001",
    grantID: f.grant.id,
    grantVersion: f.grant.version,
    policy: { permissions: ["read"], projectIDs: ["project-one"], sessionIDs: [], expiresAt: Date.now() + 60000 },
    allowLoopbackHTTP: true,
  })
  const member = await SecureChannel.createIdentity()
  const attacker = await SecureChannel.createIdentity()
  const signed = await DeviceRoster.sign(f.device, {
    version: 1,
    accountID: "account_roster_fixture_001",
    sequence: 1,
    issuedAt: 0,
    devices: [
      { publicKey: f.device.publicKey, label: "Root", signer: true, addedAt: 0 },
      { publicKey: member.publicKey, label: "Member", signer: false, addedAt: 0 },
    ].sort((a, b) => (a.publicKey < b.publicKey ? -1 : 1)),
  })
  const forged = await rosterClient(f, attacker, signed, (hello) => ({ ...hello, signingKey: member.publicKey }))
  await closed(forged.transport.ws)
  expect(f.grants.accountTrust()?.acceptedSequence).toBe(0)
  expect(f.grants.list()).toHaveLength(1)
  let version: number | undefined
  for (let index = 0; index < 2; index++) {
    const started = await rosterClient(f, member, signed)
    const accepted = await started.pending.finish(
      JSON.parse(Buffer.from(await started.transport.receive(), "base64url").toString()),
      f.grants.identity.publicKey,
    )
    const envelope = JSON.parse(
      new TextDecoder().decode(await accepted.channel.open(await started.transport.receive())),
    )
    expect(envelope).toMatchObject({
      type: "roster",
      status: "approved",
      grant: { publicKey: member.publicKey, permissions: ["read"] },
    })
    if (version !== undefined) expect(envelope.grant.version).toBe(version)
    version = envelope.grant.version
    const request: ControlAgent.Request = {
      version: 1,
      requestID: crypto.randomUUID(),
      hostID: f.grants.hostID,
      runtimeID: f.runtimeID,
      grantID: envelope.grant.id,
      grantVersion: envelope.grant.version,
      method: "session.get",
      sessionID: "session-one",
      payload: {},
    }
    started.transport.ws.send(await accepted.channel.seal(new TextEncoder().encode(JSON.stringify(request))))
    expect(
      JSON.parse(new TextDecoder().decode(await accepted.channel.open(await started.transport.receive()))),
    ).toMatchObject({ type: "result", data: { title: "Authorized" } })
    started.transport.ws.close()
  }
  expect(f.grants.list()).toHaveLength(2)
  const outsider = await rosterClient(f, attacker)
  await closed(outsider.transport.ws)
  const fork = {
    ...signed,
    roster: { ...signed.roster, devices: signed.roster.devices.map((device) => ({ ...device, label: "fork" })) },
  }
  const rejected = await rosterClient(f, member, fork)
  await closed(rejected.transport.ws)
  expect(f.grants.list()).toHaveLength(2)
})

test("browser roster channel consumes encrypted approval and authenticates RPC with an independently pinned host key", async () => {
  const root = await mkdtemp(path.join(os.tmpdir(), "miao-roster-browser-"))
  cleanup.push(() => rm(root, { recursive: true, force: true }))
  const grants = await DeviceGrants.load(path.join(root, "devices.json"))
  cleanup.push(() => grants.close())
  const owner = await SecureChannel.createIdentity()
  const member = await SecureChannel.createIdentity()
  const accountID = "account_roster_fixture_001"
  const original = await grants.approve({
    publicKey: owner.publicKey,
    label: "Root",
    permissions: ["read"],
    projectIDs: ["project-one"],
    sessionIDs: [],
    expiresAt: Date.now() + 60000,
  })
  const runtimeID = crypto.randomUUID()
  const ticket = "t".repeat(43)
  const hub = ControlHub.listen({
    port: 0,
    access: {
      fetch: async () => undefined,
      host: async (_request, _hostID, requestedRuntime) =>
        requestedRuntime === runtimeID ? { accountID, valid: () => true } : undefined,
      client: async (request) =>
        request.headers.get("sec-websocket-protocol")?.includes("miao.ticket." + ticket)
          ? { accountID, runtimeID, protocol: "miao.control.v1", valid: () => true }
          : undefined,
    },
  })
  cleanup.push(() => hub.stop())
  const hubURL = `http://127.0.0.1:${hub.port}`
  await grants.bindAccount({
    hubURL,
    accountID,
    grantID: original.id,
    grantVersion: original.version,
    policy: { permissions: ["read"], projectIDs: ["project-one"], sessionIDs: [], expiresAt: Date.now() + 60000 },
    allowLoopbackHTTP: true,
  })
  const roster = await DeviceRoster.sign(owner, {
    version: 1,
    accountID,
    sequence: 1,
    issuedAt: 0,
    devices: [
      { publicKey: owner.publicKey, label: "Root", signer: true, addedAt: 0 },
      { publicKey: member.publicKey, label: "Member", signer: false, addedAt: 0 },
    ].sort((a, b) => (a.publicKey < b.publicKey ? -1 : 1)),
  })
  const agent = ControlAgent.connect({
    hubURL,
    accountID,
    hostToken: "h".repeat(43),
    runtimeID,
    grants,
    allowLoopbackHTTP: true,
    projectForSession: async () => "project-one",
    methods: { "session.get": async () => ({ title: "Authenticated browser" }) },
  })
  cleanup.push(() => agent.stop())
  const deadline = Date.now() + 3000
  while (!agent.connected() && Date.now() < deadline) await Bun.sleep(5)
  expect(agent.connected()).toBe(true)
  const target = { hostID: grants.hostID, runtimeID }
  const connection = await BrowserChannel.connect({
    hubURL,
    target,
    ticket,
    identity: member,
    trustedHostKey: grants.identity.publicKey,
    allowLoopbackHTTP: true,
    roster: { accountID, snapshot: roster },
  })
  expect(connection.grant?.publicKey).toBe(member.publicKey)
  const rpc = RemoteRPC.make({
    transport: connection,
    target,
    grant: connection.grant!,
    identityPublicKey: member.publicKey,
  })
  try {
    expect(await rpc.request("session.get", { sessionID: "session-one", payload: {} })).toEqual({
      title: "Authenticated browser",
    })
  } finally {
    rpc.close()
  }
})

test("Hub-nominated account must match the rosterClaim account before admission", async () => {
  const directory = await mkdtemp(path.join(os.tmpdir(), "miao-agent-nominee-"))
  cleanup.push(() => rm(directory, { recursive: true, force: true }))
  const grants = await DeviceGrants.load(path.join(directory, "devices.json"))
  const identity = await SecureChannel.createIdentity()
  const hubURL = "http://127.0.0.1:1/"
  const accountID = "account_roster_fixture_001"
  const approved = await grants.approve({
    publicKey: identity.publicKey,
    label: "Root",
    permissions: ["read"],
    projectIDs: ["project-one"],
    sessionIDs: [],
    expiresAt: Date.now() + 600000,
  })
  await grants.bindAccount({
    hubURL,
    accountID,
    grantID: approved.id,
    grantVersion: approved.version,
    policy: { permissions: ["read"], projectIDs: ["project-one"], sessionIDs: [], expiresAt: approved.expiresAt },
    allowLoopbackHTTP: true,
  })
  const roster = await DeviceRoster.sign(identity, {
    version: 1,
    accountID,
    sequence: 1,
    issuedAt: 0,
    devices: [{ publicKey: identity.publicKey, label: "Root", signer: true, addedAt: 0 }],
  })
  await grants.acceptRoster(hubURL, roster)
  const outsider = await SecureChannel.createIdentity()
  await expect(grants.authorizeRosterDevice(hubURL, accountID, outsider.publicKey)).rejects.toThrow()
  expect(grants.list().some((grant) => grant.publicKey === outsider.publicKey)).toBe(false)
  expect(grants.accountTrust()).toMatchObject({ accountID, acceptedSequence: 1 })
  grants.close()
})

test("owner opt-in auto-admits same-account devices without scanning", async () => {
  const f = await fixture({ "session.get": async () => ({ title: "Authorized" }) })
  const rootGrant = await f.grants.approve({
    publicKey: f.grants.identity.publicKey,
    label: "Host",
    permissions: ["read", "prompt"],
    projectIDs: ["project-one"],
    sessionIDs: [],
    expiresAt: Date.now() + 60000,
  })
  await f.grants.bindAccount({
    hubURL: f.base,
    accountID: "account_roster_fixture_001",
    grantID: rootGrant.id,
    grantVersion: rootGrant.version,
    policy: {
      permissions: ["read"],
      projectIDs: ["project-one"],
      sessionIDs: [],
      expiresAt: Date.now() + 60000,
      autoAdmit: true,
    },
    allowLoopbackHTTP: true,
  })
  const newcomer = await SecureChannel.createIdentity()
  const started = await rosterClient(f, newcomer)
  const accepted = await started.pending.finish(
    JSON.parse(Buffer.from(await started.transport.receive(), "base64url").toString()),
    f.grants.identity.publicKey,
  )
  const envelope = JSON.parse(new TextDecoder().decode(await accepted.channel.open(await started.transport.receive())))
  expect(envelope).toMatchObject({ version: 1, type: "roster", status: "approved" })
  expect(envelope.grant.publicKey).toBe(newcomer.publicKey)
  const trust = f.grants.accountTrust()
  expect(trust?.acceptedSequence).toBe(1)
  expect(trust?.devices.some((device) => device.publicKey === newcomer.publicKey && !device.signer)).toBe(true)
  expect(
    f.grants.authorizeRosterDevice(f.base, "account_roster_fixture_001", newcomer.publicKey),
  ).resolves.toMatchObject({
    publicKey: newcomer.publicKey,
  })
  started.transport.ws.close()
})

test("auto admission stays off without the owner toggle", async () => {
  const f = await fixture({ "session.get": async () => ({ title: "Authorized" }) })
  const rootGrant = await f.grants.approve({
    publicKey: f.grants.identity.publicKey,
    label: "Host",
    permissions: ["read"],
    projectIDs: ["project-one"],
    sessionIDs: [],
    expiresAt: Date.now() + 60000,
  })
  await f.grants.bindAccount({
    hubURL: f.base,
    accountID: "account_roster_fixture_001",
    grantID: rootGrant.id,
    grantVersion: rootGrant.version,
    policy: { permissions: ["read"], projectIDs: ["project-one"], sessionIDs: [], expiresAt: Date.now() + 60000 },
    allowLoopbackHTTP: true,
  })
  const newcomer = await SecureChannel.createIdentity()
  const started = await rosterClient(f, newcomer)
  await closed(started.transport.ws)
  expect(f.grants.list().filter((grant) => grant.publicKey === newcomer.publicKey)).toHaveLength(0)
  expect(f.grants.accountTrust()?.devices.map((device) => device.publicKey)).toEqual([f.grants.identity.publicKey])
})

test("resolveWebSocketProxy honors HTTPS_PROXY and respects NO_PROXY and loopback", () => {
  const remote = new URL("wss://hub.mtty.dev/v1/host")
  expect(
    ControlAgent.resolveWebSocketProxy(remote, {
      HTTPS_PROXY: "http://127.0.0.1:8118",
      NO_PROXY: "localhost,127.0.0.1",
    }),
  ).toBe("http://127.0.0.1:8118")
  expect(
    ControlAgent.resolveWebSocketProxy(remote, {
      HTTPS_PROXY: "http://127.0.0.1:8118",
      NO_PROXY: "localhost,.mtty.dev",
    }),
  ).toBeUndefined()
  expect(
    ControlAgent.resolveWebSocketProxy(new URL("ws://127.0.0.1:4600/v1/host"), {
      HTTP_PROXY: "http://127.0.0.1:8118",
    }),
  ).toBeUndefined()
  expect(
    ControlAgent.resolveWebSocketProxy(remote, {
      HTTPS_PROXY: "http://127.0.0.1:8118",
      NO_PROXY: "*",
    }),
  ).toBeUndefined()
})

test("long-polling session.events does not block concurrent session.upload or session.get", async () => {
  const enteredPoll = Promise.withResolvers<void>()
  const releasePoll = Promise.withResolvers<void>()
  cleanup.push(() => releasePoll.resolve())
  const f = await fixture({
    "session.events": async (_request, context) => {
      enteredPoll.resolve()
      await releasePoll.promise
      context.authorize()
      return { data: [], cursor: 0, hasMore: false }
    },
    "session.upload": async (_request, context) => {
      context.authorize()
      return { status: "completed", received: 10, done: false }
    },
  })
  const peer = await client(f)
  const pollID = crypto.randomUUID()
  const uploadID = crypto.randomUUID()
  await peer.send(peer.request({ requestID: pollID, method: "session.events", payload: { after: 0, waitMs: 10_000 } }))
  await enteredPoll.promise
  await peer.send(
    peer.request({
      requestID: uploadID,
      method: "session.upload",
      operationID: crypto.randomUUID(),
      payload: { uploadID: "up_concurrent01", name: "clip.mov", offset: 0, totalBytes: 10, data: "aGVsbG8=", done: false },
    }),
  )
  const firstReply = (await peer.receive()) as { type: string; requestID: string; data?: { status?: string } }
  expect(firstReply.type).toBe("result")
  expect(firstReply.requestID).toBe(uploadID)
  expect(firstReply.data?.status).toBe("completed")
  releasePoll.resolve()
  const pollReply = (await peer.receive()) as { type: string; requestID: string }
  expect(pollReply.type).toBe("result")
  expect(pollReply.requestID).toBe(pollID)
})

test("serializes multi-chunk replies per peer so concurrent session.events and session.get never interleave chunks", async () => {
  const bigBody = "x".repeat(280 * 1024)
  const f = await fixture({
    "session.events": async () => ({ data: [{ id: "big", body: bigBody }], cursor: 1, hasMore: false }),
    "session.get": async () => ({ title: "concurrent-small" }),
  })
  const peer = await client(f)
  const eventsID = crypto.randomUUID()
  const smallIDs = [crypto.randomUUID(), crypto.randomUUID(), crypto.randomUUID()]
  await peer.send(peer.request({ requestID: eventsID, method: "session.events", payload: { after: 0 } }))
  for (const id of smallIDs) {
    await peer.send(peer.request({ requestID: id, method: "session.get" }))
  }
  const received = new Map<string, unknown>()
  let activeTransfer: { id: string; total: number; next: number; chunks: Buffer[] } | undefined
  while (received.size < 1 + smallIDs.length) {
    const frame = (await peer.receive()) as Record<string, unknown>
    if (frame.type === "chunk") {
      if (!activeTransfer) {
        expect(frame.index).toBe(0)
        activeTransfer = {
          id: String(frame.transferID),
          total: Number(frame.total),
          next: 0,
          chunks: [],
        }
      }
      expect(frame.transferID).toBe(activeTransfer.id)
      expect(frame.index).toBe(activeTransfer.next)
      activeTransfer.chunks.push(Buffer.from(String(frame.payload), "base64url"))
      activeTransfer.next += 1
      if (activeTransfer.next === activeTransfer.total) {
        const assembled = JSON.parse(Buffer.concat(activeTransfer.chunks).toString()) as {
          type: string
          requestID: string
          data?: unknown
        }
        expect(assembled.type).toBe("result")
        received.set(assembled.requestID, assembled.data)
        activeTransfer = undefined
      }
      continue
    }
    // Any non-chunk frame arriving mid-transfer would trip iOS/Android ResponseAssembler into protocolBlocked.
    expect(activeTransfer).toBeUndefined()
    expect(frame.type).toBe("result")
    received.set(String(frame.requestID), frame.data)
  }
  expect(received.has(eventsID)).toBe(true)
  for (const id of smallIDs) {
    expect(received.get(id)).toEqual({ title: "concurrent-small" })
  }
})

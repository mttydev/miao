import { EngineHttpClient } from "@miao/client/engine"
import { ControlHostRunner } from "../src/host-runner"

if (process.argv.includes("register")) {
  const { register } = await import("./register")
  await register()
  process.exit(0)
}

const filename = process.env.MIAO_REMOTE_CONTROL_CONFIG
const url = process.env.MIAO_ENGINE_HTTP_URL
const token = process.env.MIAO_ENGINE_HTTP_TOKEN
const runtimeID = process.env.MIAO_RUNTIME_ID
if (!filename || !url || !token || !runtimeID)
  throw new Error(
    "set MIAO_REMOTE_CONTROL_CONFIG, MIAO_ENGINE_HTTP_URL, MIAO_ENGINE_HTTP_TOKEN and MIAO_RUNTIME_ID",
  )

const configuration = await ControlHostRunner.readConfiguration(filename)
const desktopMode =
  process.env.MIAO_REMOTE_HOST_MODE?.trim().toLowerCase() === "desktop" ||
  process.env.MIAO_REMOTE_DISABLE_MTTY === "1" ||
  /(?:^|\s)[(（]desktop[)）]\s*$/i.test(configuration.name?.trim() ?? "")
const client = new EngineHttpClient({ url, token })
const runner = await ControlHostRunner.start({
  ...configuration,
  runtimeID,
  ...(desktopMode ? { mtty: false as const, desktopMode: true } : {}),
  ...(process.env.MIAO_REMOTE_STORAGE ? { storage: process.env.MIAO_REMOTE_STORAGE } : {}),
  engine: {
    request: (method, params) => client.request(method, params),
    command: (method) => client.request(method),
    admit: (input, resume, attachments) => client.admit(input, resume, [...(attachments ?? [])]),
  },
})
console.log(`remote host ${runner.hostID} runtime ${runner.runtimeID} on ${configuration.hubURL}`)

const parent = process.ppid
const state: { stopping: boolean; watchdog?: ReturnType<typeof setInterval> } = { stopping: false }
const stop = async () => {
  if (state.stopping) return
  state.stopping = true
  if (state.watchdog) clearInterval(state.watchdog)
  await runner.stop()
  await client.close()
  process.exit(0)
}
// On Windows, terminating the parent `miao serve` process does not deliver
// SIGTERM to this sidecar; exit promptly when the parent disappears so an
// orphaned sidecar cannot hold the hub host slot.
state.watchdog = setInterval(() => {
  if (parent <= 1) return
  if (process.ppid !== parent) {
    void stop()
    return
  }
  try {
    process.kill(parent, 0)
  } catch {
    void stop()
  }
}, 2_000)
state.watchdog.unref()
process.on("SIGINT", () => void stop())
process.on("SIGTERM", () => void stop())
await new Promise(() => {})

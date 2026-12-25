import { chmod, mkdir, readFile, rename, writeFile } from "node:fs/promises"
import os from "node:os"
import path from "node:path"
import { defaultHubURL } from "../src/client-settings"
import { DeviceGrants } from "../src/grants"
import { HubSetup } from "../src/hub-setup"

/**
 * Register this machine's stable host identity with a Hub account and write the
 * owner-only control document. Account credentials stay in memory: the file
 * receives only the host-scoped relay token.
 *
 * Defaults to GitHub OAuth against `https://hub.mtty.dev` so signing in from
 * mtty or the CLI takes one browser approval with no manual relay URL or QR
 * pairing. Supplying `MIAO_HUB_EMAIL` and `MIAO_HUB_PASSWORD` preserves the
 * legacy email/password flow for self-hosted relays.
 */
export async function register() {
  const filename = process.env.MIAO_REMOTE_CONTROL_CONFIG?.trim() || defaultConfigPath()
  const hubURL = process.env.MIAO_HUB_URL?.trim() || defaultHubURL
  const email = process.env.MIAO_HUB_EMAIL?.trim()
  const password = process.env.MIAO_HUB_PASSWORD
  const bearerToken = process.env.MIAO_HUB_BEARER_TOKEN?.trim()
  const provider = process.env.MIAO_HUB_PROVIDER?.trim() || "github"
  const hostBase = os.hostname().trim() || "miao"
  const name = process.env.MIAO_HUB_HOST_NAME?.trim() || `${hostBase} (mtty)`
  const grantFile = path.resolve(
    path.dirname(filename),
    process.env.MIAO_REMOTE_GRANT_FILE ?? "devices.json",
  )
  const allowLoopbackHTTP = process.env.MIAO_HUB_ALLOW_LOOPBACK === "1"
  const grants = await DeviceGrants.load(grantFile)
  const existing = await readConfiguration(filename)
  let configuration: { hubURL: string; hostToken: string; accountID?: string } | undefined
  let accountProfile: HubSetup.AccountProfile | undefined
  const runtime: HubSetup.Runtime = {
    get: async () => ({
      enabled: configuration !== undefined,
      connected: false,
      hostID: grants.hostID,
      hostPublicKey: grants.identity.publicKey,
      ...(configuration ?? {}),
    }),
    configure: async (input) => {
      configuration = input
      const value = {
        ...existing,
        ...input,
        name,
        ...(accountProfile?.name ? { accountName: accountProfile.name } : {}),
        ...(accountProfile?.email ? { accountEmail: accountProfile.email } : {}),
        publishAll: true,
        grantFile: path.relative(path.dirname(filename), grantFile) || path.basename(grantFile),
      }
      await mkdir(path.dirname(filename), { recursive: true })
      const temporary = `${filename}.${process.pid}.tmp`
      await writeFile(temporary, JSON.stringify(value, null, 2) + "\n", { mode: 0o600 })
      if (process.platform !== "win32") await chmod(temporary, 0o600)
      await rename(temporary, filename)
      return runtime.get()
    },
  }

  if (bearerToken) {
    await HubSetup.connectWithBearerToken({
      hubURL,
      token: bearerToken,
      name,
      runtime,
      onAccountProfile: (profile) => {
        accountProfile = profile
      },
      allowLoopbackHTTP,
    })
  } else if (email && password) {
    await HubSetup.connect({
      hubURL,
      email,
      password,
      name,
      runtime,
      onAccountProfile: (profile) => {
        accountProfile = profile
      },
      allowLoopbackHTTP,
    })
  } else {
    await registerWithOAuth({
      hubURL,
      provider,
      name,
      runtime,
      onAccountProfile: (profile) => {
        accountProfile = profile
      },
      allowLoopbackHTTP,
    })
  }
  console.log(`registered host ${grants.hostID} (${name}) in ${filename}`)
  console.log(`run: miao serve --remote-host ${filename}`)
}

if (import.meta.main) await register()

async function registerWithOAuth(input: {
  hubURL: string
  provider: string
  name: string
  runtime: HubSetup.Runtime
  onAccountProfile?: (profile: HubSetup.AccountProfile) => void
  allowLoopbackHTTP: boolean
}) {
  let resolveCode!: (code: string) => void
  let rejectCode!: (error: Error) => void
  const codePromise = new Promise<string>((resolve, reject) => {
    resolveCode = resolve
    rejectCode = reject
  })
  let settled = false
  const server = Bun.serve({
    hostname: "127.0.0.1",
    port: 0,
    fetch(request) {
      const url = new URL(request.url)
      const code = url.searchParams.get("code")
      const error = url.searchParams.get("error")
      if (code && !settled) {
        settled = true
        resolveCode(code)
        return new Response(SUCCESS_HTML, {
          headers: { "content-type": "text/html; charset=utf-8" },
        })
      }
      if (error && !settled) {
        settled = true
        rejectCode(new Error(`OAuth login failed: ${error}`))
        return new Response(FAILURE_HTML, {
          status: 400,
          headers: { "content-type": "text/html; charset=utf-8" },
        })
      }
      return new Response("Waiting for authorization…", { status: 400 })
    },
  })
  const timer = setTimeout(() => {
    if (!settled) {
      settled = true
      rejectCode(new Error("OAuth login timed out"))
    }
  }, 5 * 60 * 1000)
  try {
    const callbackURL = `http://127.0.0.1:${server.port}/`
    await HubSetup.connectWithOAuth({
      hubURL: input.hubURL,
      provider: input.provider,
      name: input.name,
      runtime: input.runtime,
      onAccountProfile: input.onAccountProfile,
      callbackURL,
      allowLoopbackHTTP: input.allowLoopbackHTTP,
      open: async (authorizeURL) => {
        console.error(`Opening browser for ${input.provider} sign-in: ${authorizeURL}`)
        await openBrowser(authorizeURL)
      },
      waitForCode: () => codePromise,
    })
  } finally {
    clearTimeout(timer)
    await server.stop(true)
  }
}

export function browserOpenCommand(url: string, platform = process.platform) {
  if (platform === "win32") {
    return {
      command: [
        "powershell",
        "-NoProfile",
        "-NonInteractive",
        "-WindowStyle",
        "Hidden",
        "-Command",
        "Start-Process -FilePath $env:MIAO_OPEN_URL",
      ],
      env: { ...process.env, MIAO_OPEN_URL: url },
    }
  }
  return {
    command: platform === "darwin" ? ["open", url] : ["xdg-open", url],
    env: process.env,
  }
}

async function openBrowser(url: string) {
  if (!/^https?:\/\//i.test(url)) return
  const spec = browserOpenCommand(url)
  const proc = Bun.spawn(spec.command, {
    env: spec.env,
    stdout: "ignore",
    stderr: "ignore",
  })
  await proc.exited.catch(() => undefined)
}

function defaultConfigPath() {
  const explicit = process.env.MIAO_DATA_HOME?.trim()
  if (explicit) return path.join(explicit, "remote-host.json")
  const xdg = process.env.XDG_DATA_HOME?.trim()
  if (xdg) return path.join(xdg, "miao", "remote-host.json")
  const home = process.env.HOME?.trim() || process.env.USERPROFILE?.trim() || os.homedir()
  return path.join(home, ".local", "share", "miao", "remote-host.json")
}

async function readConfiguration(filename: string) {
  return readFile(filename, "utf8").then(
    (text) => {
      const value: unknown = JSON.parse(text)
      if (typeof value !== "object" || value === null || Array.isArray(value))
        throw new Error("the control document is not an object")
      return value as Record<string, unknown>
    },
    (error: NodeJS.ErrnoException) => {
      if (error.code === "ENOENT") return {}
      throw new Error(`refusing to replace ${filename}: ${error.message}`)
    },
  )
}

const SUCCESS_HTML = `<!doctype html>
<html lang="zh-CN">
<meta charset="utf-8">
<title>miao · 登录成功</title>
<body style="font-family:system-ui,-apple-system,sans-serif;display:grid;place-items:center;min-height:100vh;margin:0;background:#0e0e11;color:#f3f3ef;">
  <div style="text-align:center;max-width:360px;padding:24px;">
    <h2 style="margin:0 0 8px;">登录成功</h2>
    <p style="margin:0;color:#9d9da6;">已连接至 mhub，可以关闭此页面回到 mtty。</p>
  </div>
</body>
</html>`

const FAILURE_HTML = `<!doctype html>
<html lang="zh-CN">
<meta charset="utf-8">
<title>miao · 登录未完成</title>
<body style="font-family:system-ui,-apple-system,sans-serif;display:grid;place-items:center;min-height:100vh;margin:0;background:#0e0e11;color:#f3f3ef;">
  <div style="text-align:center;max-width:360px;padding:24px;">
    <h2 style="margin:0 0 8px;">登录未完成</h2>
    <p style="margin:0;color:#9d9da6;">授权已取消或失败，请回到 mtty 重试。</p>
  </div>
</body>
</html>`

export type VerifyPreset = {
  id: string
  label: string
  command: string
}

export const VERIFY_PRESETS: ReadonlyArray<VerifyPreset> = [
  { id: "bun-test", label: "bun test", command: "bun test" },
  { id: "npm-test", label: "npm test", command: "npm test" },
  { id: "cargo-test", label: "cargo test", command: "cargo test" },
  { id: "pytest", label: "pytest", command: "pytest" },
  { id: "go-test", label: "go test", command: "go test ./..." },
]

const VERIFY_CMD_PREFIX = "miao.desktop.verifyCmd.v1:"

export function loadWorkspaceVerifyCommand(
  workspace: string,
  storage: Pick<Storage, "getItem"> = localStorage,
): string {
  try {
    const saved = storage.getItem(`${VERIFY_CMD_PREFIX}${workspace}`)?.trim()
    return saved || ""
  } catch {
    return ""
  }
}

export function saveWorkspaceVerifyCommand(
  workspace: string,
  command: string,
  storage: Pick<Storage, "setItem" | "removeItem"> = localStorage,
) {
  const key = `${VERIFY_CMD_PREFIX}${workspace}`
  const trimmed = command.trim()
  try {
    if (!trimmed) {
      storage.removeItem(key)
      return
    }
    storage.setItem(key, trimmed)
  } catch {}
}

export function trimVerifyOutput(output: string, maxChars = 3600): string {
  const clean = output.replace(/\x1b\[[0-9;]*[a-zA-Z]/g, "").trim()
  if (clean.length <= maxChars) return clean
  const head = Math.floor(maxChars * 0.25)
  const tail = maxChars - head
  return `${clean.slice(0, head)}\n…[middle trimmed]…\n${clean.slice(clean.length - tail)}`
}

export function buildVerifyFixPrompt(input: {
  command: string
  exitCode?: number
  output: string
  isZh: boolean
}): string {
  const excerpt = trimVerifyOutput(input.output, 3200)
  const code = input.exitCode ?? 1
  if (input.isZh) {
    return [
      `运行验收命令 \`${input.command}\` 失败（退出码 ${code}）。请定位根本原因，修复代码并重新运行该验收命令，直到完全通过：`,
      "",
      "```",
      excerpt || "(无标准输出)",
      "```",
    ].join("\n")
  }
  return [
    `Verification command \`${input.command}\` failed (exit code ${code}). Please diagnose the root cause, fix the code, and re-run the command until it passes cleanly:`,
    "",
    "```",
    excerpt || "(no output)",
    "```",
  ].join("\n")
}

export type AutomationSchedule =
  | { kind: "interval"; minutes: number }
  | { kind: "daily"; time: string }
  | { kind: "weekdays"; time: string }
  | { kind: "custom"; cron: string }

export type WorkspaceAutomation = {
  id: string
  workspace: string
  name: string
  prompt: string
  schedule: AutomationSchedule
  enabled: boolean
  createdAt: number
  lastRunAt?: number
  lastSessionId?: string
}

const AUTOMATIONS_STORAGE_KEY = "miao.desktop.automations.v1"

export function loadAutomations(
  storage: Pick<Storage, "getItem"> = localStorage,
): WorkspaceAutomation[] {
  try {
    const raw = storage.getItem(AUTOMATIONS_STORAGE_KEY)
    if (!raw) return []
    const parsed = JSON.parse(raw)
    if (!Array.isArray(parsed)) return []
    return parsed.filter(
      (item): item is WorkspaceAutomation =>
        Boolean(item) &&
        typeof item === "object" &&
        typeof item.id === "string" &&
        typeof item.workspace === "string" &&
        typeof item.name === "string" &&
        typeof item.prompt === "string" &&
        typeof item.enabled === "boolean",
    )
  } catch {
    return []
  }
}

export function saveAutomations(
  list: ReadonlyArray<WorkspaceAutomation>,
  storage: Pick<Storage, "setItem"> = localStorage,
) {
  try {
    storage.setItem(AUTOMATIONS_STORAGE_KEY, JSON.stringify(list))
  } catch {}
}

export function clearLegacyAutomations(storage: Pick<Storage, "removeItem"> = localStorage) {
  try {
    storage.removeItem(AUTOMATIONS_STORAGE_KEY)
  } catch {}
}

export function parseClockTime(raw: string): { hour: number; minute: number } | undefined {
  const match = raw.trim().match(/^(\d{1,2}):(\d{2})$/)
  if (!match) return undefined
  const hour = Number(match[1])
  const minute = Number(match[2])
  if (!Number.isInteger(hour) || !Number.isInteger(minute)) return undefined
  if (hour < 0 || hour > 23 || minute < 0 || minute > 59) return undefined
  return { hour, minute }
}

export function isValidFiveFieldCron(raw: string): boolean {
  const normalized = raw.trim().replace(/\s+/g, " ")
  if (!normalized || normalized.length > 256) return false
  const parts = normalized.split(" ")
  if (parts.length !== 5) return false
  return /^[0-9*,\-/ ]+$/.test(normalized)
}

export function scheduleToCronExpression(schedule: AutomationSchedule): string {
  if (schedule.kind === "custom") {
    return schedule.cron.trim().replace(/\s+/g, " ")
  }
  if (schedule.kind === "interval") {
    const mins = Math.max(5, Math.min(1440, Math.round(schedule.minutes)))
    if (mins === 60) return "0 * * * *"
    if (mins < 60) return `*/${mins} * * * *`
    const hours = Math.max(1, Math.min(23, Math.round(mins / 60)))
    return hours === 1 ? "0 * * * *" : `0 */${hours} * * *`
  }
  const parsed = parseClockTime(schedule.time) ?? { hour: 9, minute: 0 }
  if (schedule.kind === "weekdays") {
    return `${parsed.minute} ${parsed.hour} * * 1-5`
  }
  return `${parsed.minute} ${parsed.hour} * * *`
}

export function formatScheduleLabel(schedule: AutomationSchedule, isZh: boolean): string {
  if (schedule.kind === "custom") {
    return schedule.cron.trim()
  }
  if (schedule.kind === "interval") {
    const mins = Math.max(5, Math.round(schedule.minutes))
    if (mins % 60 === 0) {
      const hours = mins / 60
      return isZh ? `每 ${hours} 小时` : `Every ${hours}h`
    }
    return isZh ? `每 ${mins} 分钟` : `Every ${mins}m`
  }
  if (schedule.kind === "weekdays") {
    return isZh ? `工作日 ${schedule.time}` : `Weekdays ${schedule.time}`
  }
  return isZh ? `每天 ${schedule.time}` : `Daily ${schedule.time}`
}

export function formatCronHumanLabel(expr: string, isZh: boolean): string {
  const parts = expr.trim().split(/\s+/)
  if (parts.length !== 5) return expr.trim()
  const [min, hour, dom, mon, dow] = parts
  if (dom === "*" && mon === "*") {
    if (min === "0" && hour === "*" && dow === "*") {
      return isZh ? "每小时整点" : "Every hour"
    }
    const everyMin = min.match(/^\*\/(\d+)$/)
    if (everyMin && hour === "*" && dow === "*") {
      return isZh ? `每 ${everyMin[1]} 分钟` : `Every ${everyMin[1]}m`
    }
    const everyHour = hour.match(/^\*\/(\d+)$/)
    if (min === "0" && everyHour && dow === "*") {
      return isZh ? `每 ${everyHour[1]} 小时` : `Every ${everyHour[1]}h`
    }
    if (/^\d{1,2}$/.test(min) && /^\d{1,2}$/.test(hour)) {
      const clock = `${hour.padStart(2, "0")}:${min.padStart(2, "0")}`
      if (dow === "*") return isZh ? `每天 ${clock}` : `Daily ${clock}`
      if (dow === "1-5") return isZh ? `工作日 ${clock}` : `Weekdays ${clock}`
    }
  }
  return expr.trim()
}

export function formatNextOccurrence(
  ms: number | null | undefined,
  isZh: boolean,
  now = Date.now(),
): string {
  if (typeof ms !== "number" || !Number.isFinite(ms) || ms <= 0) {
    return isZh ? "无后续触发" : "No next run"
  }
  const target = new Date(ms)
  const current = new Date(now)
  const hh = String(target.getHours()).padStart(2, "0")
  const mm = String(target.getMinutes()).padStart(2, "0")
  const sameDay =
    target.getFullYear() === current.getFullYear() &&
    target.getMonth() === current.getMonth() &&
    target.getDate() === current.getDate()
  if (sameDay) return isZh ? `今天 ${hh}:${mm}` : `Today ${hh}:${mm}`
  const tomorrow = new Date(current)
  tomorrow.setDate(current.getDate() + 1)
  const isTomorrow =
    target.getFullYear() === tomorrow.getFullYear() &&
    target.getMonth() === tomorrow.getMonth() &&
    target.getDate() === tomorrow.getDate()
  if (isTomorrow) return isZh ? `明天 ${hh}:${mm}` : `Tomorrow ${hh}:${mm}`
  const mo = String(target.getMonth() + 1).padStart(2, "0")
  const da = String(target.getDate()).padStart(2, "0")
  return `${mo}/${da} ${hh}:${mm}`
}

export function isAutomationDue(task: WorkspaceAutomation, now = Date.now()): boolean {
  if (!task.enabled) return false
  if (task.schedule.kind === "custom") return false
  if (task.schedule.kind === "interval") {
    const ms = Math.max(5, task.schedule.minutes) * 60_000
    if (!task.lastRunAt) return now - task.createdAt >= ms
    return now - task.lastRunAt >= ms
  }

  const parsed = parseClockTime(task.schedule.time)
  if (!parsed) return false
  const date = new Date(now)
  const day = date.getDay()
  if (task.schedule.kind === "weekdays" && (day === 0 || day === 6)) return false

  const scheduledToday = new Date(
    date.getFullYear(),
    date.getMonth(),
    date.getDate(),
    parsed.hour,
    parsed.minute,
    0,
    0,
  ).getTime()

  if (now < scheduledToday) return false
  if (task.lastRunAt && task.lastRunAt >= scheduledToday) return false
  if (!task.lastRunAt && task.createdAt > scheduledToday) return false
  return true
}

export function automationPresets(isZh: boolean): Array<{
  name: string
  prompt: string
  schedule: AutomationSchedule
}> {
  if (isZh) {
    return [
      {
        name: "每日晨会变更摘要",
        prompt: "总结当前仓库最近 24 小时的 git log 提交变更、未提交改动与潜在风险，输出精简晨会清单。",
        schedule: { kind: "weekdays", time: "09:00" },
      },
      {
        name: "定时测试回归巡检",
        prompt: "运行本仓库核心测试与类型检查，如有失败请定位根因并整理修复建议。",
        schedule: { kind: "interval", minutes: 60 },
      },
      {
        name: "依赖与安全隐患巡检",
        prompt: "检查 git status、待处理 TODO 以及近期改动中可能遗漏的边界条件或硬编码风险。",
        schedule: { kind: "daily", time: "18:00" },
      },
    ]
  }
  return [
    {
      name: "Daily Standup Summary",
      prompt: "Summarize git commits from the last 24h, uncommitted changes, and key risks into a crisp standup brief.",
      schedule: { kind: "weekdays", time: "09:00" },
    },
    {
      name: "Hourly Test Health Check",
      prompt: "Run the repository's core test suite and typecheck, then report any regressions with root-cause notes.",
      schedule: { kind: "interval", minutes: 60 },
    },
    {
      name: "End-of-Day Hygiene Audit",
      prompt: "Inspect git status, open TODOs, and recent changes for edge cases or hardcoded secrets.",
      schedule: { kind: "daily", time: "18:00" },
    },
  ]
}

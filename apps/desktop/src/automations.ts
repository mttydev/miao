export type AutomationSchedule =
  | { kind: "interval"; minutes: number }
  | { kind: "daily"; time: string }
  | { kind: "weekdays"; time: string }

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

export function parseClockTime(raw: string): { hour: number; minute: number } | undefined {
  const match = raw.trim().match(/^(\d{1,2}):(\d{2})$/)
  if (!match) return undefined
  const hour = Number(match[1])
  const minute = Number(match[2])
  if (!Number.isInteger(hour) || !Number.isInteger(minute)) return undefined
  if (hour < 0 || hour > 23 || minute < 0 || minute > 59) return undefined
  return { hour, minute }
}

export function formatScheduleLabel(schedule: AutomationSchedule, isZh: boolean): string {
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

export function isAutomationDue(task: WorkspaceAutomation, now = Date.now()): boolean {
  if (!task.enabled) return false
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
  // Avoid firing hours-old missed schedules immediately if created after today's slot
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

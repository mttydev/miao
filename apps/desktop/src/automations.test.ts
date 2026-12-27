import { describe, expect, test } from "bun:test"
import {
  automationPresets,
  formatCronHumanLabel,
  formatNextOccurrence,
  formatScheduleLabel,
  isAutomationDue,
  isValidFiveFieldCron,
  loadAutomations,
  parseClockTime,
  saveAutomations,
  scheduleToCronExpression,
  type WorkspaceAutomation,
} from "./automations"

function memoryStorage() {
  const map = new Map<string, string>()
  return {
    getItem: (k: string) => map.get(k) ?? null,
    setItem: (k: string, v: string) => {
      map.set(k, v)
    },
  }
}

describe("automations", () => {
  test("persists and reloads workspace automations safely", () => {
    const store = memoryStorage()
    expect(loadAutomations(store)).toEqual([])
    const item: WorkspaceAutomation = {
      id: "auto_1",
      workspace: "/repo",
      name: "Daily check",
      prompt: "run tests",
      schedule: { kind: "daily", time: "09:00" },
      enabled: true,
      createdAt: 1000,
    }
    saveAutomations([item], store)
    expect(loadAutomations(store)).toEqual([item])
  })

  test("converts schedules to 5-field cron expressions and validates custom syntax", () => {
    expect(scheduleToCronExpression({ kind: "weekdays", time: "09:00" })).toBe("0 9 * * 1-5")
    expect(scheduleToCronExpression({ kind: "daily", time: "18:30" })).toBe("30 18 * * *")
    expect(scheduleToCronExpression({ kind: "interval", minutes: 15 })).toBe("*/15 * * * *")
    expect(scheduleToCronExpression({ kind: "interval", minutes: 60 })).toBe("0 * * * *")
    expect(scheduleToCronExpression({ kind: "interval", minutes: 120 })).toBe("0 */2 * * *")
    expect(scheduleToCronExpression({ kind: "custom", cron: "  30 8  * * 1,3,5 " })).toBe("30 8 * * 1,3,5")
    expect(isValidFiveFieldCron("0 9 * * 1-5")).toBe(true)
    expect(isValidFiveFieldCron("@daily")).toBe(false)
    expect(isValidFiveFieldCron("0 9 * *")).toBe(false)
  })

  test("formats cron expressions and next occurrences cleanly", () => {
    expect(formatCronHumanLabel("0 9 * * 1-5", true)).toBe("工作日 09:00")
    expect(formatCronHumanLabel("30 18 * * *", false)).toBe("Daily 18:30")
    expect(formatCronHumanLabel("*/15 * * * *", true)).toBe("每 15 分钟")
    expect(formatCronHumanLabel("0 */2 * * *", false)).toBe("Every 2h")
    expect(formatCronHumanLabel("0 * * * *", true)).toBe("每小时整点")
    expect(formatCronHumanLabel("15 8 * * 1,3", false)).toBe("15 8 * * 1,3")

    const now = new Date(2026, 11, 27, 10, 0, 0).getTime()
    const todayLater = new Date(2026, 11, 27, 18, 0, 0).getTime()
    const tomorrowMorning = new Date(2026, 11, 28, 9, 0, 0).getTime()
    expect(formatNextOccurrence(todayLater, true, now)).toBe("今天 18:00")
    expect(formatNextOccurrence(tomorrowMorning, false, now)).toBe("Tomorrow 09:00")
    expect(formatNextOccurrence(null, true, now)).toBe("无后续触发")
  })

  test("evaluates interval, daily, and weekday schedules accurately", () => {
    const base: WorkspaceAutomation = {
      id: "a1",
      workspace: "/repo",
      name: "Hourly",
      prompt: "test",
      schedule: { kind: "interval", minutes: 30 },
      enabled: true,
      createdAt: 0,
    }
    expect(isAutomationDue(base, 29 * 60_000)).toBe(false)
    expect(isAutomationDue(base, 30 * 60_000)).toBe(true)

    const mondayMorning = new Date(2026, 11, 28, 9, 5, 0).getTime()
    const sundayMorning = new Date(2026, 11, 27, 9, 5, 0).getTime()
    const weekdayTask: WorkspaceAutomation = {
      ...base,
      schedule: { kind: "weekdays", time: "09:00" },
      createdAt: new Date(2026, 11, 20, 8, 0, 0).getTime(),
    }
    expect(isAutomationDue(weekdayTask, sundayMorning)).toBe(false)
    expect(isAutomationDue(weekdayTask, mondayMorning)).toBe(true)
    expect(isAutomationDue({ ...weekdayTask, lastRunAt: mondayMorning }, mondayMorning + 60_000)).toBe(false)
  })

  test("parses clock times and formats localized labels", () => {
    expect(parseClockTime("09:30")).toEqual({ hour: 9, minute: 30 })
    expect(parseClockTime("25:00")).toBeUndefined()
    expect(formatScheduleLabel({ kind: "interval", minutes: 120 }, true)).toBe("每 2 小时")
    expect(formatScheduleLabel({ kind: "weekdays", time: "09:00" }, false)).toBe("Weekdays 09:00")
    expect(automationPresets(true).length).toBe(3)
    expect(automationPresets(false).length).toBe(3)
  })
})

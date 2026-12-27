import { describe, expect, test } from "bun:test"
import {
  formatScheduleLabel,
  isAutomationDue,
  loadAutomations,
  parseClockTime,
  saveAutomations,
  type WorkspaceAutomation,
} from "./automations"

describe("automations", () => {
  test("persists and reloads workspace automations safely", () => {
    const map = new Map<string, string>()
    const store = {
      getItem: (k: string) => map.get(k) ?? null,
      setItem: (k: string, v: string) => void map.set(k, v),
    }

    const item: WorkspaceAutomation = {
      id: "auto_1",
      workspace: "/repo",
      name: "Daily brief",
      prompt: "Summarize git log",
      schedule: { kind: "daily", time: "09:00" },
      enabled: true,
      createdAt: 1000,
    }
    saveAutomations([item], store)
    expect(loadAutomations(store)).toEqual([item])

    map.set("miao.desktop.automations.v1", "corrupt")
    expect(loadAutomations(store)).toEqual([])
  })

  test("evaluates interval, daily, and weekday schedules accurately", () => {
    const intervalTask: WorkspaceAutomation = {
      id: "a1",
      workspace: "/repo",
      name: "Health check",
      prompt: "Run tests",
      schedule: { kind: "interval", minutes: 30 },
      enabled: true,
      createdAt: 0,
      lastRunAt: 10 * 60_000,
    }
    expect(isAutomationDue(intervalTask, 35 * 60_000)).toBe(false)
    expect(isAutomationDue(intervalTask, 40 * 60_000)).toBe(true)

    // Monday 2026-12-28 09:05 local time
    const mondayMorning = new Date(2026, 11, 28, 9, 5, 0).getTime()
    const sundayMorning = new Date(2026, 11, 27, 9, 5, 0).getTime()
    const weekdayTask: WorkspaceAutomation = {
      id: "a2",
      workspace: "/repo",
      name: "Standup",
      prompt: "Summarize",
      schedule: { kind: "weekdays", time: "09:00" },
      enabled: true,
      createdAt: new Date(2026, 11, 26, 8, 0, 0).getTime(),
    }
    expect(isAutomationDue(weekdayTask, sundayMorning)).toBe(false)
    expect(isAutomationDue(weekdayTask, mondayMorning)).toBe(true)
    expect(isAutomationDue({ ...weekdayTask, lastRunAt: mondayMorning }, mondayMorning + 60_000)).toBe(false)
  })

  test("parses clock times and formats localized labels", () => {
    expect(parseClockTime("09:30")).toEqual({ hour: 9, minute: 30 })
    expect(parseClockTime("25:00")).toBeUndefined()
    expect(formatScheduleLabel({ kind: "interval", minutes: 60 }, true)).toBe("每 1 小时")
    expect(formatScheduleLabel({ kind: "weekdays", time: "09:00" }, false)).toBe("Weekdays 09:00")
  })
})

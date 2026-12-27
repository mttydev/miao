import { describe, expect, test } from "bun:test"
import type { EngineSessionSummary } from "@miao/app"
import { collectNeedsYouItems } from "./needs-you"

function makeSession(id: string, overrides: Partial<EngineSessionSummary> = {}): EngineSessionSummary {
  return {
    id,
    title: `Task ${id}`,
    updatedAt: 1_000,
    pinned: false,
    archived: false,
    ...overrides,
  }
}

describe("collectNeedsYouItems", () => {
  test("prioritizes approval, question, and failed over unread finished background tasks", () => {
    const items = collectNeedsYouItems({
      sessions: [
        makeSession("s1", { title: "Finished refactor", updatedAt: 5_000 }),
        makeSession("s2", { title: "Needs approval", updatedAt: 2_000 }),
        makeSession("s3", { title: "Archived finished", archived: true, updatedAt: 9_000 }),
        makeSession("s4", { title: "Older finished", updatedAt: 3_000 }),
      ],
      selectedId: "s2",
      selectedStatus: "approval",
      finishedIds: new Set(["s1", "s3", "s4"]),
      fallbackTitle: "New Task",
    })

    expect(items.map((item) => [item.sessionId, item.kind])).toEqual([
      ["s2", "approval"],
      ["s1", "finished"],
      ["s4", "finished"],
    ])
  })

  test("returns empty list when nothing needs user attention", () => {
    const items = collectNeedsYouItems({
      sessions: [makeSession("s1")],
      selectedId: "s1",
      selectedStatus: "running",
      finishedIds: new Set(),
      fallbackTitle: "New Task",
    })
    expect(items).toEqual([])
  })
})

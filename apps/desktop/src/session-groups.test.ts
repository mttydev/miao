import { describe, expect, test } from "bun:test"
import {
  assignSessionToGroup,
  createSessionGroup,
  deleteSessionGroup,
  isExternalSyncedSession,
  renameSessionGroup,
  toggleGroupCollapsed,
  toggleSectionCollapsed,
  type SessionGroupState,
} from "./session-groups"

const base: SessionGroupState = {
  groups: [],
  assignments: {},
  collapsedSections: {},
  mode: "custom",
}

describe("session-groups", () => {
  test("creates, renames, collapses, and assigns sessions to custom groups", () => {
    const created = createSessionGroup(base, "  竞赛方案  ", "sage")
    expect(created).toBeDefined()
    const groupId = created!.group.id
    expect(created!.group.name).toBe("竞赛方案")
    expect(created!.group.color).toBe("sage")

    const assigned = assignSessionToGroup(created!.state, "ses_1", groupId)
    expect(assigned.assignments.ses_1).toBe(groupId)

    const renamed = renameSessionGroup(assigned, groupId, "前端改造", "slate")
    expect(renamed.groups[0]?.name).toBe("前端改造")
    expect(renamed.groups[0]?.color).toBe("slate")

    const folded = toggleGroupCollapsed(renamed, groupId)
    expect(folded.groups[0]?.collapsed).toBe(true)

    const ungrouped = assignSessionToGroup(folded, "ses_1", undefined)
    expect(ungrouped.assignments.ses_1).toBeUndefined()
  })

  test("deleting a group removes only the group and preserves ungrouped sessions", () => {
    const first = createSessionGroup(base, "A", "vermilion")!
    const second = createSessionGroup(first.state, "B", "amber")!
    const assigned = assignSessionToGroup(
      assignSessionToGroup(second.state, "ses_a", first.group.id),
      "ses_b",
      second.group.id,
    )
    const afterDelete = deleteSessionGroup(assigned, first.group.id)
    expect(afterDelete.groups.map((group) => group.name)).toEqual(["B"])
    expect(afterDelete.assignments.ses_a).toBeUndefined()
    expect(afterDelete.assignments.ses_b).toBe(second.group.id)
  })

  test("toggles section collapse state independently", () => {
    const collapsed = toggleSectionCollapsed(base, "folder:/work/miao")
    expect(collapsed.collapsedSections["folder:/work/miao"]).toBe(true)
    const reopened = toggleSectionCollapsed(collapsed, "folder:/work/miao")
    expect(reopened.collapsedSections["folder:/work/miao"]).toBe(false)
  })

  test("identifies external synced sessions and expands default-collapsed sections on first click", () => {
    expect(isExternalSyncedSession("ext_claude_a1b2c3d4e5f6")).toBe(true)
    expect(isExternalSyncedSession("ses_a1b2c3d4e5f6")).toBe(false)

    const expanded = toggleSectionCollapsed(base, "external", true)
    expect(expanded.collapsedSections.external).toBe(false)
    const collapsedAgain = toggleSectionCollapsed(expanded, "external", true)
    expect(collapsedAgain.collapsedSections.external).toBe(true)
  })
})

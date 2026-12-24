export type SidebarGroupMode = "custom" | "folder"

export type SessionGroupColor = "vermilion" | "ink" | "slate" | "sage" | "amber" | "plum"

export type SessionGroup = {
  id: string
  name: string
  color: SessionGroupColor
  collapsed?: boolean
}

export type SessionGroupState = {
  groups: SessionGroup[]
  assignments: Record<string, string>
  collapsedSections: Record<string, boolean>
  mode: SidebarGroupMode
}

export const GROUP_COLORS: ReadonlyArray<{ id: SessionGroupColor; dot: string }> = [
  { id: "vermilion", dot: "#d4551d" },
  { id: "amber", dot: "#ec7f44" },
  { id: "plum", dot: "#943612" },
  { id: "ink", dot: "#1c1c1e" },
  { id: "slate", dot: "#636369" },
  { id: "sage", dot: "#a1a1a8" },
]

const STORAGE_KEY = "miao.desktop.session-groups.v1"

const EMPTY_STATE: SessionGroupState = {
  groups: [],
  assignments: {},
  collapsedSections: {},
  mode: "custom",
}

const VALID_COLORS = new Set<string>(GROUP_COLORS.map((item) => item.id))

export function groupColorDot(color: SessionGroupColor | undefined): string {
  return GROUP_COLORS.find((item) => item.id === color)?.dot ?? GROUP_COLORS[0].dot
}

export function loadSessionGroupState(): SessionGroupState {
  try {
    const raw = localStorage.getItem(STORAGE_KEY)
    if (!raw) return { ...EMPTY_STATE, groups: [], assignments: {}, collapsedSections: {} }
    const parsed = JSON.parse(raw) as Partial<SessionGroupState>
    const groups: SessionGroup[] = Array.isArray(parsed.groups)
      ? parsed.groups
          .filter(
            (item): item is SessionGroup =>
              Boolean(item) && typeof item.id === "string" && item.id.length > 0 && typeof item.name === "string" && item.name.trim().length > 0,
          )
          .map((item) => ({
            id: item.id,
            name: item.name.trim(),
            color: VALID_COLORS.has(item.color) ? item.color : "vermilion",
            collapsed: Boolean(item.collapsed),
          }))
      : []
    const validGroupIds = new Set(groups.map((group) => group.id))
    const assignments: Record<string, string> = {}
    if (parsed.assignments && typeof parsed.assignments === "object") {
      for (const [sessionId, groupId] of Object.entries(parsed.assignments)) {
        if (typeof groupId === "string" && validGroupIds.has(groupId)) {
          assignments[sessionId] = groupId
        }
      }
    }
    const collapsedSections: Record<string, boolean> = {}
    if (parsed.collapsedSections && typeof parsed.collapsedSections === "object") {
      for (const [key, value] of Object.entries(parsed.collapsedSections)) {
        if (typeof value === "boolean") collapsedSections[key] = value
      }
    }
    const mode: SidebarGroupMode = parsed.mode === "folder" ? "folder" : "custom"
    return { groups, assignments, collapsedSections, mode }
  } catch {
    return { ...EMPTY_STATE, groups: [], assignments: {}, collapsedSections: {} }
  }
}

export function saveSessionGroupState(state: SessionGroupState): void {
  try {
    localStorage.setItem(STORAGE_KEY, JSON.stringify(state))
  } catch {}
}

export function createSessionGroup(
  state: SessionGroupState,
  name: string,
  color: SessionGroupColor = "vermilion",
): { state: SessionGroupState; group: SessionGroup } | undefined {
  const trimmed = name.trim()
  if (!trimmed) return undefined
  const group: SessionGroup = {
    id: `grp_${crypto.randomUUID().replaceAll("-", "").slice(0, 12)}`,
    name: trimmed,
    color,
    collapsed: false,
  }
  return {
    group,
    state: {
      ...state,
      groups: [...state.groups, group],
    },
  }
}

export function renameSessionGroup(
  state: SessionGroupState,
  groupId: string,
  name: string,
  color?: SessionGroupColor,
): SessionGroupState {
  const trimmed = name.trim()
  if (!trimmed) return state
  return {
    ...state,
    groups: state.groups.map((group) =>
      group.id === groupId ? { ...group, name: trimmed, color: color ?? group.color } : group,
    ),
  }
}

export function deleteSessionGroup(state: SessionGroupState, groupId: string): SessionGroupState {
  const nextAssignments = Object.fromEntries(
    Object.entries(state.assignments).filter(([, assigned]) => assigned !== groupId),
  )
  return {
    ...state,
    groups: state.groups.filter((group) => group.id !== groupId),
    assignments: nextAssignments,
  }
}

export function assignSessionToGroup(
  state: SessionGroupState,
  sessionId: string,
  groupId: string | undefined,
): SessionGroupState {
  if (!groupId) {
    if (!(sessionId in state.assignments)) return state
    const next = { ...state.assignments }
    delete next[sessionId]
    return { ...state, assignments: next }
  }
  if (!state.groups.some((group) => group.id === groupId)) return state
  return {
    ...state,
    assignments: {
      ...state.assignments,
      [sessionId]: groupId,
    },
  }
}

export function toggleGroupCollapsed(state: SessionGroupState, groupId: string): SessionGroupState {
  return {
    ...state,
    groups: state.groups.map((group) =>
      group.id === groupId ? { ...group, collapsed: !group.collapsed } : group,
    ),
  }
}

export function isExternalSyncedSession(sessionId: string): boolean {
  return sessionId.startsWith("ext_")
}

export function toggleSectionCollapsed(
  state: SessionGroupState,
  sectionKey: string,
  defaultCollapsed = false,
): SessionGroupState {
  const current = state.collapsedSections[sectionKey] ?? defaultCollapsed
  return {
    ...state,
    collapsedSections: {
      ...state.collapsedSections,
      [sectionKey]: !current,
    },
  }
}

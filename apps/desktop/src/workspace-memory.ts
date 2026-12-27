export type WorkspaceDocKind = "memory" | "agents"

export type WorkspaceDocContent = {
  exists: boolean
  path: string
  content: string
}

export function workspaceDocRelativePath(kind: WorkspaceDocKind): string {
  return kind === "memory" ? ".miao/MEMORY.md" : "AGENTS.md"
}

export function workspaceDocTemplate(kind: WorkspaceDocKind, isZh: boolean): string {
  if (kind === "memory") {
    if (isZh) {
      return [
        "# 项目长期记忆（.miao/MEMORY.md）",
        "",
        "## 核心架构与入口",
        "- 主要目录与关键入口文件：",
        "",
        "## 常用命令（构建 / 测试 / 检查）",
        "- 构建：",
        "- 测试：",
        "",
        "## 已知坑点与团队约定",
        "- 不要修改或绕过：",
        "",
      ].join("\n")
    }
    return [
      "# Workspace Memory (.miao/MEMORY.md)",
      "",
      "## Architecture & Entry Points",
      "- Key directories and entry files:",
      "",
      "## Frequent Commands (Build / Test / Lint)",
      "- Build:",
      "- Test:",
      "",
      "## Pitfalls & Team Conventions",
      "- Important constraints:",
      "",
    ].join("\n")
  }

  if (isZh) {
    return [
      "# AGENTS.md — AI 编程规范",
      "",
      "## 工作流规则",
      "- 修改前先阅读相关文件与现有测试，改动后运行对应检查。",
      "- 保持改动聚焦，不顺手重构无关代码。",
      "",
      "## 代码风格与安全边界",
      "- 遵循仓库现有命名、类型与错误处理规范。",
      "- 严禁硬编码密钥、Token 或私有地址。",
      "",
    ].join("\n")
  }
  return [
    "# AGENTS.md — AI Engineering Rules",
    "",
    "## Workflow Rules",
    "- Read relevant files and tests before editing; run targeted verification after changes.",
    "- Keep changes focused and avoid unrelated refactors.",
    "",
    "## Style & Safety",
    "- Match existing naming, typing, and error-handling conventions.",
    "- Never hardcode secrets, tokens, or private infrastructure details.",
    "",
  ].join("\n")
}

export function buildGenerateWorkspaceDocPrompt(kind: WorkspaceDocKind, isZh: boolean): string {
  const rel = workspaceDocRelativePath(kind)
  if (isZh) {
    if (kind === "memory") {
      return `请快速扫描当前项目目录结构、核心入口、常用构建/测试脚本以及关键配置，生成或更新精炼实用的 \`${rel}\`（控制在 60 行以内），方便后续所有对话直接复用项目记忆。`
    }
    return `请快速扫描当前项目的语言栈、包管理器、测试/类型检查命令和代码风格约定，生成或更新一份清晰可执行的 \`${rel}\`（控制在 80 行以内），作为 AI 协助开发本仓库的规范说明书。`
  }
  if (kind === "memory") {
    return `Scan this repository's layout, key entry points, build/test commands, and important conventions, then create or update a concise \`${rel}\` (under 60 lines) so future sessions start with accurate project memory.`
  }
  return `Scan this repository's toolchain, test/typecheck commands, and coding conventions, then create or update a concise, actionable \`${rel}\` (under 80 lines) for AI coding agents working in this repo.`
}

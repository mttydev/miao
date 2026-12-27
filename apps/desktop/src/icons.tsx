import { useTheme } from "@miao/ui/theme/context"
import type { Component, JSX } from "solid-js"
import miaoCatDark from "./assets/miao-cat-dark.png"
import miaoCatLight from "./assets/miao-cat-light.png"

/**
 * Clean 24-grid stroke icon set tailored for the desktop studio shell so every
 * glyph matches @miao/ui's visual weight consistently across Windows, macOS,
 * and Linux.
 *
 * Each icon receives a factory `() => JSX.Element` rather than a pre-created
 * element because SolidJS evaluates JSX directly into real DOM nodes; sharing
 * one node across multiple icon instances would move it into the last rendered
 * SVG and leave earlier icons blank.
 */
function make(name: string, paths: () => JSX.Element, filled = false): Component<{ class?: string }> {
  return (props) => (
    <svg
      viewBox="0 0 24 24"
      width="16"
      height="16"
      class={props.class}
      aria-hidden="true"
      fill={filled ? "currentColor" : "none"}
      stroke={filled ? "none" : "currentColor"}
      stroke-width="2"
      stroke-linecap="round"
      stroke-linejoin="round"
      data-icon={name}
    >
      {paths()}
    </svg>
  )
}

export const MiaoCatIcon: Component<{ class?: string }> = (props) => {
  const theme = useTheme()
  return (
    <img
      src={theme.mode() === "dark" ? miaoCatDark : miaoCatLight}
      alt="miao"
      class={`select-none object-contain ${props.class ?? "size-6"}`}
      draggable={false}
    />
  )
}

export const SendIcon = make("send", () => <path d="M12 19V5M5 12l7-7 7 7" />)

export const StopIcon = make("stop", () => <rect x="6.5" y="6.5" width="11" height="11" rx="2" />, true)

export const PinIcon = make(
  "pin",
  () => (
    <path d="M12 17v5M9 10.76a2 2 0 0 1-1.11 1.79l-1.78.9A2 2 0 0 0 5 15.24V16a1 1 0 0 0 1 1h12a1 1 0 0 0 1-1v-.76a2 2 0 0 0-1.11-1.79l-1.78-.9A2 2 0 0 1 15 10.76V7a1 1 0 0 1 1-1 2 2 0 0 0 0-4H8a2 2 0 0 0 0 4 1 1 0 0 1 1 1z" />
  ),
)

export const TrashIcon = make(
  "trash",
  () => <path d="M3 6h18M19 6v14a2 2 0 0 1-2 2H7a2 2 0 0 1-2-2V6M8 6V4a2 2 0 0 1 2-2h4a2 2 0 0 1 2 2v2M10 11v6M14 11v6" />,
)

export const FolderIcon = make(
  "folder",
  () => <path d="M4 20h16a2 2 0 0 0 2-2V8a2 2 0 0 0-2-2h-7.93a2 2 0 0 1-1.66-.9l-.82-1.2A2 2 0 0 0 7.93 3H4a2 2 0 0 0-2 2v13c0 1.1.9 2 2 2Z" />,
)

export const GitBranchIcon = make("git-branch", () => (
  <>
    <line x1="6" y1="3" x2="6" y2="15" />
    <circle cx="18" cy="6" r="3" />
    <circle cx="6" cy="18" r="3" />
    <path d="M18 9a9 9 0 0 1-9 9" />
  </>
))

export const TerminalIcon = make("terminal", () => (
  <>
    <polyline points="4 17 10 11 4 5" />
    <line x1="12" y1="19" x2="20" y2="19" />
  </>
))

export const CheckCircleIcon = make("check-circle", () => (
  <>
    <circle cx="12" cy="12" r="9" />
    <path d="m9 12 2 2 4-4" />
  </>
))

export const ClockIcon = make("clock", () => (
  <>
    <circle cx="12" cy="12" r="9" />
    <polyline points="12 7 12 12 15 14" />
  </>
))

export const AlertCircleIcon = make("alert-circle", () => (
  <>
    <circle cx="12" cy="12" r="9" />
    <line x1="12" y1="8" x2="12" y2="12" />
    <line x1="12" y1="16" x2="12.01" y2="16" />
  </>
))

export const ShieldIcon = make("shield", () => <path d="M12 22s8-4 8-10V5l-8-3-8 3v7c0 6 8 10 8 10z" />)

export const SidebarLeftIcon = make("sidebar-left", () => (
  <>
    <rect x="3" y="4" width="18" height="16" rx="2" />
    <line x1="9" y1="4" x2="9" y2="20" />
  </>
))

export const SidebarRightIcon = make("sidebar-right", () => (
  <>
    <rect x="3" y="4" width="18" height="16" rx="2" />
    <line x1="15" y1="4" x2="15" y2="20" />
  </>
))

export const PaperclipIcon = make(
  "paperclip",
  () => <path d="m21.44 11.05-9.19 9.19a6 6 0 0 1-8.49-8.49l8.57-8.57A4 4 0 1 1 18 8.84l-8.59 8.57a2 2 0 0 1-2.83-2.83l8.49-8.48" />,
)

export const SunIcon = make("sun", () => (
  <>
    <circle cx="12" cy="12" r="4" />
    <path d="M12 2v2M12 20v2M4.93 4.93l1.41 1.41M17.66 17.66l1.41 1.41M2 12h2M20 12h2M6.34 17.66l-1.41 1.41M19.07 4.93l-1.41 1.41" />
  </>
))

export const MoonIcon = make("moon", () => <path d="M21 12.79A9 9 0 1 1 11.21 3 7 7 0 0 0 21 12.79z" />)

export const MonitorIcon = make("monitor", () => (
  <>
    <rect x="2" y="3" width="20" height="14" rx="2" />
    <line x1="8" y1="21" x2="16" y2="21" />
    <line x1="12" y1="17" x2="12" y2="21" />
  </>
))

export const CommandIcon = make(
  "command",
  () => (
    <path d="M18 3a3 3 0 0 0-3 3v12a3 3 0 0 0 3 3 3 3 0 0 0 3-3 3 3 0 0 0-3-3H6a3 3 0 0 0-3 3 3 3 0 0 0 3 3 3 3 0 0 0 3-3V6a3 3 0 0 0-3-3 3 3 0 0 0-3 3 3 3 0 0 0 3 3h12a3 3 0 0 0 3-3 3 3 0 0 0-3-3z" />
  ),
)

export const ChevronRightIcon = make("chevron-right", () => <polyline points="9 18 15 12 9 6" />)

export const ChevronDownIcon = make("chevron-down", () => <polyline points="6 9 12 15 18 9" />)

export const FileCodeIcon = make("file-code", () => (
  <>
    <path d="M14.5 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V7.5L14.5 2z" />
    <polyline points="14 2 14 8 20 8" />
    <path d="m10 13-2 2 2 2M14 17l2-2-2-2" />
  </>
))

export const RefreshIcon = make("refresh", () => (
  <>
    <path d="M3 12a9 9 0 0 1 9-9 9.75 9.75 0 0 1 6.74 2.74L21 8" />
    <path d="M21 3v5h-5" />
    <path d="M21 12a9 9 0 0 1-9 9 9.75 9.75 0 0 1-6.74-2.74L3 16" />
    <path d="M8 16H3v5" />
  </>
))

export const ForkIcon = make("fork", () => (
  <>
    <circle cx="12" cy="18" r="3" />
    <circle cx="6" cy="6" r="3" />
    <circle cx="18" cy="6" r="3" />
    <path d="M18 9v2c0 .6-.4 1-1 1H7c-.6 0-1-.4-1-1V9" />
    <path d="M12 12v3" />
  </>
))

export const ExternalLinkIcon = make("external-link", () => (
  <>
    <path d="M18 13v6a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V8a2 2 0 0 1 2-2h6" />
    <polyline points="15 3 21 3 21 9" />
    <line x1="10" y1="14" x2="21" y2="3" />
  </>
))

export const WrenchIcon = make(
  "wrench",
  () => <path d="M14.7 6.3a1 1 0 0 0 0 1.4l1.6 1.6a1 1 0 0 0 1.4 0l3.77-3.77a6 6 0 0 1-7.94 7.94l-6.91 6.91a2.12 2.12 0 0 1-3-3l6.91-6.91a6 6 0 0 1 7.94-7.94l-3.76 3.76z" />,
)

export const BrainIcon = make("brain", () => (
  <>
    <path d="M9.5 2A2.5 2.5 0 0 1 12 4.5v15a2.5 2.5 0 0 1-4.96.44 2.5 2.5 0 0 1-2.96-3.08 3 3 0 0 1-.34-5.58 2.5 2.5 0 0 1 1.32-4.24 2.5 2.5 0 0 1 1.98-3A2.5 2.5 0 0 1 9.5 2Z" />
    <path d="M14.5 2A2.5 2.5 0 0 0 12 4.5v15a2.5 2.5 0 0 0 4.96.44 2.5 2.5 0 0 0 2.96-3.08 3 3 0 0 0 .34-5.58 2.5 2.5 0 0 0-1.32-4.24 2.5 2.5 0 0 0-1.98-3A2.5 2.5 0 0 0 14.5 2Z" />
  </>
))

export const DiffIcon = make("diff", () => <path d="M12 3v14M5 10h14M5 21h14" />)

export const LayersIcon = make("layers", () => (
  <>
    <polygon points="12 2 2 7 12 12 22 7 12 2" />
    <polyline points="2 17 12 22 22 17" />
    <polyline points="2 12 12 17 22 12" />
  </>
))

export const SettingsIcon = make("settings", () => (
  <>
    <circle cx="12" cy="12" r="3" />
    <path d="M19.4 15a1.65 1.65 0 0 0 .33 1.82l.06.06a2 2 0 1 1-2.83 2.83l-.06-.06a1.65 1.65 0 0 0-1.82-.33 1.65 1.65 0 0 0-1 1.51V21a2 2 0 1 1-4 0v-.09a1.65 1.65 0 0 0-1-1.51 1.65 1.65 0 0 0-1.82.33l-.06.06a2 2 0 1 1-2.83-2.83l.06-.06a1.65 1.65 0 0 0 .33-1.82 1.65 1.65 0 0 0-1.51-1H3a2 2 0 1 1 0-4h.09a1.65 1.65 0 0 0 1.51-1 1.65 1.65 0 0 0-.33-1.82l-.06-.06a2 2 0 1 1 2.83-2.83l.06.06a1.65 1.65 0 0 0 1.82.33h.01a1.65 1.65 0 0 0 1-1.51V3a2 2 0 1 1 4 0v.09a1.65 1.65 0 0 0 1 1.51 1.65 1.65 0 0 0 1.82-.33l.06-.06a2 2 0 1 1 2.83 2.83l-.06.06a1.65 1.65 0 0 0-.33 1.82v.01a1.65 1.65 0 0 0 1.51 1H21a2 2 0 1 1 0 4h-.09a1.65 1.65 0 0 0-1.51 1z" />
  </>
))

export const DownloadIcon = make("download", () => (
  <>
    <path d="M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4" />
    <polyline points="7 10 12 15 17 10" />
    <line x1="12" y1="15" x2="12" y2="3" />
  </>
))

export const XIcon = make("x", () => (
  <>
    <line x1="18" y1="6" x2="6" y2="18" />
    <line x1="6" y1="6" x2="18" y2="18" />
  </>
))

export const HistoryIcon = make("history", () => (
  <>
    <path d="M3 12a9 9 0 1 0 9-9 9.75 9.75 0 0 0-6.74 2.74L3 8" />
    <path d="M3 3v5h5" />
    <path d="M12 7v5l4 2" />
  </>
))

export const ArrowUpRightIcon = make("arrow-up-right", () => (
  <>
    <path d="M7 17 17 7" />
    <path d="M7 7h10v10" />
  </>
))

export const ArrowDownLeftIcon = make("arrow-down-left", () => (
  <>
    <path d="M17 7 7 17" />
    <path d="M17 17H7V7" />
  </>
))

export const SparklesIcon = make("sparkles", () => (
  <>
    <path d="m12 3-1.9 5.8a2 2 0 0 1-1.3 1.3L3 12l5.8 1.9a2 2 0 0 1 1.3 1.3L12 21l1.9-5.8a2 2 0 0 1 1.3-1.3L21 12l-5.8-1.9a2 2 0 0 1-1.3-1.3Z" />
    <path d="M5 3v4M3 5h4" />
  </>
))

export const CompassIcon = make("compass", () => (
  <>
    <circle cx="12" cy="12" r="9" />
    <polygon points="16.24 7.76 14.12 14.12 7.76 16.24 9.88 9.88 16.24 7.76" />
  </>
))

export const ListChecksIcon = make("list-checks", () => (
  <>
    <path d="m3 17 2 2 4-4" />
    <path d="m3 7 2 2 4-4" />
    <path d="M13 6h8M13 12h8M13 18h8" />
  </>
))

export const BarChartIcon = make("bar-chart", () => (
  <>
    <line x1="18" y1="20" x2="18" y2="10" />
    <line x1="12" y1="20" x2="12" y2="4" />
    <line x1="6" y1="20" x2="6" y2="14" />
  </>
))

export const GaugeIcon = make("gauge", () => (
  <>
    <path d="m12 14 4-4" />
    <path d="M3.34 19a10 10 0 1 1 17.32 0" />
  </>
))

export const WalletIcon = make("wallet", () => (
  <>
    <path d="M19 7V5a2 2 0 0 0-2-2H5a2 2 0 0 0 0 4h14a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V5" />
    <circle cx="16.5" cy="13" r="1" />
  </>
))

export const CoinsIcon = make("coins", () => (
  <>
    <circle cx="8" cy="8" r="6" />
    <path d="M18.09 10.37A6 6 0 1 1 10.34 18" />
    <path d="M7 6h1v4" />
  </>
))

export const ZapIcon = make("zap", () => (
  <polygon points="13 2 3 14 12 14 11 22 21 10 12 10 13 2" />
))

export const RepeatIcon = make("repeat", () => (
  <>
    <path d="m17 2 4 4-4 4" />
    <path d="M3 11v-1a4 4 0 0 1 4-4h14" />
    <path d="m7 22-4-4 4-4" />
    <path d="M21 13v1a4 4 0 0 1-4 4H3" />
  </>
))

export const TargetIcon = make("target", () => (
  <>
    <circle cx="12" cy="12" r="9" />
    <circle cx="12" cy="12" r="5" />
    <circle cx="12" cy="12" r="1.5" />
  </>
))

export const GlobeIcon = make("globe", () => (
  <>
    <circle cx="12" cy="12" r="9" />
    <path d="M3 12h18" />
    <path d="M12 3a14 14 0 0 1 0 18 14 14 0 0 1 0-18" />
  </>
))

export const CpuIcon = make("cpu", () => (
  <>
    <rect x="6" y="6" width="12" height="12" rx="2" />
    <rect x="9.5" y="9.5" width="5" height="5" rx="0.5" />
    <path d="M9 2v4M15 2v4M9 18v4M15 18v4M2 9h4M2 15h4M18 9h4M18 15h4" />
  </>
))

export const KeyIcon = make("key", () => (
  <>
    <circle cx="7.5" cy="15.5" r="4.5" />
    <path d="m21 2-9.6 9.6" />
    <path d="m15.5 7.5 3 3L22 7l-3-3" />
  </>
))

export const SearchIcon = make("search", () => (
  <>
    <circle cx="11" cy="11" r="7" />
    <path d="m21 21-4.3-4.3" />
  </>
))

export const CopyIcon = make("copy", () => (
  <>
    <rect x="9" y="9" width="13" height="13" rx="2" />
    <path d="M5 15H4a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h9a2 2 0 0 1 2 2v1" />
  </>
))

export const PlusIcon = make("plus", () => (
  <>
    <path d="M12 5v14M5 12h14" />
  </>
))

export const EyeIcon = make("eye", () => (
  <>
    <path d="M2 12s3.5-7 10-7 10 7 10 7-3.5 7-10 7-10-7-10-7Z" />
    <circle cx="12" cy="12" r="3" />
  </>
))

export const EyeOffIcon = make("eye-off", () => (
  <>
    <path d="M9.88 9.88a3 3 0 1 0 4.24 4.24" />
    <path d="M10.73 5.08A10.43 10.43 0 0 1 12 5c6.5 0 10 7 10 7a13.16 13.16 0 0 1-1.67 2.68" />
    <path d="M6.61 6.61A13.53 13.53 0 0 0 2 12s3.5 7 10 7a9.74 9.74 0 0 0 5.39-1.61" />
    <line x1="2" y1="2" x2="22" y2="22" />
  </>
))

export const PlugIcon = make("plug", () => (
  <>
    <path d="M12 22v-5" />
    <path d="M9 8V2" />
    <path d="M15 8V2" />
    <path d="M18 8v5a4 4 0 0 1-4 4h-4a4 4 0 0 1-4-4V8Z" />
  </>
))

export const MicIcon = make("mic", () => (
  <>
    <path d="M12 2a3 3 0 0 0-3 3v7a3 3 0 0 0 6 0V5a3 3 0 0 0-3-3Z" />
    <path d="M19 10v2a7 7 0 0 1-14 0v-2" />
    <line x1="12" y1="19" x2="12" y2="22" />
  </>
))

export type ProviderIconKey =
  | "openai"
  | "anthropic"
  | "google"
  | "github-copilot"
  | "deepseek"
  | "volcengine"
  | "zhipu"
  | "qwen"
  | "minimax"
  | "moonshot"
  | "xai"
  | "openrouter"
  | "groq"
  | "ollama"
  | "mistral"
  | "bedrock"
  | "terminal"
  | "generic"

export function resolveProviderIconKey(provider?: string, model?: string): ProviderIconKey {
  const p = (provider ?? "").trim().toLowerCase()
  const m = (model ?? "").trim().toLowerCase()
  const match = (s: string): ProviderIconKey | undefined => {
    if (!s) return undefined
    if (s.includes("copilot") || s.includes("github")) return "github-copilot"
    if (s.includes("openai") || s.includes("chatgpt") || s.includes("codex") || /(^|\/)(gpt-|o1|o3|o4)/.test(s)) {
      return "openai"
    }
    if (s.includes("anthropic") || s.includes("claude")) return "anthropic"
    if (s.includes("google") || s.includes("gemini") || s.includes("vertex")) return "google"
    if (s.includes("volc") || s.includes("doubao") || s.includes("ark") || s.includes("coze") || s.includes("bytedance")) {
      return "volcengine"
    }
    if (s.includes("deepseek")) return "deepseek"
    if (s.includes("zhipu") || s.includes("bigmodel") || s.includes("glm")) return "zhipu"
    if (s.includes("qwen") || s.includes("qwq") || s.includes("dashscope") || s.includes("alibaba") || s.includes("tongyi")) {
      return "qwen"
    }
    if (s.includes("minimax")) return "minimax"
    if (s.includes("moonshot") || s.includes("kimi")) return "moonshot"
    if (s.includes("xai") || s.includes("grok")) return "xai"
    if (s.includes("openrouter")) return "openrouter"
    if (s.includes("groq")) return "groq"
    if (s.includes("ollama")) return "ollama"
    if (s.includes("mistral") || s.includes("codestral") || s.includes("devstral")) return "mistral"
    if (s.includes("bedrock") || s.includes("amazon")) return "bedrock"
    if (s.includes("commandcode") || s.includes("opencode")) return "terminal"
    return undefined
  }
  return match(p) ?? match(m) ?? "generic"
}

export function ProviderIcon(props: { provider?: string; model?: string; class?: string }) {
  const kind = () => resolveProviderIconKey(props.provider, props.model)
  const cls = () => props.class ?? "size-3.5"

  const renderGlyph = () => {
    switch (kind()) {
      case "openai":
        return (
          <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" class={cls()} aria-hidden="true">
            <path d="M12 3.2a4.3 4.3 0 0 1 3.7 2.1l2.8 4.8a4.3 4.3 0 0 1-1.6 5.9l-2.6 1.5" />
            <path d="M20.2 12a4.3 4.3 0 0 1-2.1 3.7l-4.8 2.8a4.3 4.3 0 0 1-5.9-1.6l-1.5-2.6" />
            <path d="M12 20.8a4.3 4.3 0 0 1-3.7-2.1L5.5 13.9A4.3 4.3 0 0 1 7.1 8l2.6-1.5" />
            <path d="M3.8 12a4.3 4.3 0 0 1 2.1-3.7l4.8-2.8a4.3 4.3 0 0 1 5.9 1.6l1.5 2.6" />
            <polygon points="12,8.8 14.8,10.4 14.8,13.6 12,15.2 9.2,13.6 9.2,10.4" />
          </svg>
        )
      case "anthropic":
        return (
          <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" class={cls()} aria-hidden="true">
            <path d="M4.5 19L10.2 5h2.2l5.7 14" />
            <path d="M7.2 14.2h7.6" />
            <path d="M15.4 5l4.1 14" />
          </svg>
        )
      case "google":
        return (
          <svg viewBox="0 0 24 24" fill="currentColor" class={cls()} aria-hidden="true">
            <path d="M12 2c.7 5.2 4.8 9.3 10 10-5.2.7-9.3 4.8-10 10-.7-5.2-4.8-9.3-10-10 5.2-.7 9.3-4.8 10-10Z" />
          </svg>
        )
      case "github-copilot":
        return (
          <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" class={cls()} aria-hidden="true">
            <path d="M4 11.5C4 7.8 7 5 12 5s8 2.8 8 6.5v3c0 2-1.8 3.5-4 3.5H8c-2.2 0-4-1.5-4-3.5v-3Z" />
            <rect x="6.8" y="9.5" width="4.2" height="4.2" rx="1.4" />
            <rect x="13" y="9.5" width="4.2" height="4.2" rx="1.4" />
            <path d="M11 11.6h2" />
            <path d="M9.5 15.6h5" />
          </svg>
        )
      case "deepseek":
        return (
          <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" class={cls()} aria-hidden="true">
            <path d="M3.5 13.5c1.5-4.8 5.2-7.5 9.8-7.5 3.6 0 6.4 2.1 7.2 5.4-1.7.3-3.1-.4-4.1-1.5.5 2.5-.3 5.1-2.5 6.8-2.6 2-6.5 2-9.2.2-.8-.6-1.5-1.8-1.2-3.4Z" />
            <circle cx="13.8" cy="11.2" r="1" fill="currentColor" stroke="none" />
            <path d="M4.5 18.8c2.2 1.1 5 1.4 8 .6" />
          </svg>
        )
      case "volcengine":
        return (
          <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.85" stroke-linecap="round" stroke-linejoin="round" class={cls()} aria-hidden="true">
            <path d="M3 18.5 9.2 6.8a1.4 1.4 0 0 1 2.4 0l2.3 4.3 2-3.2a1.2 1.2 0 0 1 2.1.1L21 18.5Z" />
            <path d="M8.5 18.5 12 12.2l3.5 6.3" />
          </svg>
        )
      case "zhipu":
        return (
          <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" class={cls()} aria-hidden="true">
            <rect x="3.5" y="3.5" width="17" height="17" rx="4" />
            <path d="M8 8.5h8L8 15.5h8" />
          </svg>
        )
      case "qwen":
        return (
          <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" class={cls()} aria-hidden="true">
            <polygon points="12,3 19.5,7.5 19.5,16.5 12,21 4.5,16.5 4.5,7.5" />
            <circle cx="12" cy="12" r="3.2" />
            <path d="M14.3 14.3 17.5 17.5" />
          </svg>
        )
      case "minimax":
        return (
          <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" class={cls()} aria-hidden="true">
            <path d="M3.5 17V7l4.2 6.5L12 7l4.3 6.5L20.5 7v10" />
          </svg>
        )
      case "moonshot":
        return (
          <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" class={cls()} aria-hidden="true">
            <path d="M19.5 14.5A8 8 0 0 1 9.5 4.5a8.2 8.2 0 1 0 10 10Z" />
            <circle cx="16.5" cy="7.5" r="1.2" fill="currentColor" stroke="none" />
          </svg>
        )
      case "xai":
        return (
          <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.1" stroke-linecap="round" stroke-linejoin="round" class={cls()} aria-hidden="true">
            <path d="M5 19 19 5" />
            <path d="M6.5 6.5 11.5 11.5" />
            <path d="M14 14 19 19" />
          </svg>
        )
      case "openrouter":
        return (
          <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" class={cls()} aria-hidden="true">
            <circle cx="5" cy="12" r="2.2" />
            <circle cx="19" cy="6.5" r="2" />
            <circle cx="19" cy="17.5" r="2" />
            <path d="M7.2 12h4.2c1.6 0 2.5-1.1 3.3-2.7.5-1.1 1.2-2.2 2.3-2.6" />
            <path d="M11.4 12c1.6 0 2.5 1.1 3.3 2.7.5 1.1 1.2 2.2 2.3 2.6" />
          </svg>
        )
      case "groq":
        return (
          <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" class={cls()} aria-hidden="true">
            <polygon points="13 2 4 14 11.5 14 10.5 22 20 10 12.5 10 13 2" />
          </svg>
        )
      case "ollama":
        return (
          <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" class={cls()} aria-hidden="true">
            <path d="M8.5 9V4.8a1.3 1.3 0 0 1 2.4-.7L12 6.5l1.1-2.4a1.3 1.3 0 0 1 2.4.7V9" />
            <rect x="6" y="9" width="12" height="11" rx="5" />
            <circle cx="10" cy="14" r="1" fill="currentColor" stroke="none" />
            <circle cx="14" cy="14" r="1" fill="currentColor" stroke="none" />
          </svg>
        )
      case "mistral":
        return (
          <svg viewBox="0 0 24 24" fill="currentColor" class={cls()} aria-hidden="true">
            <rect x="3" y="4" width="3.5" height="3.5" rx="0.5" />
            <rect x="17.5" y="4" width="3.5" height="3.5" rx="0.5" />
            <rect x="3" y="8.5" width="7.2" height="3.5" rx="0.5" />
            <rect x="13.8" y="8.5" width="7.2" height="3.5" rx="0.5" />
            <rect x="3" y="13" width="18" height="3.5" rx="0.5" />
            <rect x="3" y="17.5" width="3.5" height="3.5" rx="0.5" />
            <rect x="10.25" y="17.5" width="3.5" height="3.5" rx="0.5" />
            <rect x="17.5" y="17.5" width="3.5" height="3.5" rx="0.5" />
          </svg>
        )
      case "bedrock":
        return (
          <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" class={cls()} aria-hidden="true">
            <path d="M12 3 4 7.5v9L12 21l8-4.5v-9L12 3Z" />
            <path d="M12 12 20 7.5M12 12 4 7.5M12 12v9" />
          </svg>
        )
      case "terminal":
        return (
          <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" class={cls()} aria-hidden="true">
            <rect x="3" y="4" width="18" height="16" rx="3.5" />
            <path d="m7.5 10 3 2.5-3 2.5" />
            <path d="M13 15h3.5" />
          </svg>
        )
      default:
        return <SparklesIcon class={cls()} />
    }
  }

  return <>{renderGlyph()}</>
}

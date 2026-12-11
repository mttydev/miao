export interface LocalPreset {
  id: string
  name: string
  baseURL: string
  models: string[]
}

export const LOCAL_PRESETS: LocalPreset[] = [
  { id: "openai", name: "OpenAI", baseURL: "https://api.openai.com/v1", models: ["gpt-4.1", "gpt-4o-mini"] },
  { id: "deepseek", name: "DeepSeek", baseURL: "https://api.deepseek.com/v1", models: ["deepseek-chat", "deepseek-reasoner"] },
  { id: "openrouter", name: "OpenRouter", baseURL: "https://openrouter.ai/api/v1", models: ["anthropic/claude-sonnet-4", "google/gemini-2.5-pro"] },
  { id: "mtok", name: "mtty.dev / mtok", baseURL: "https://my.mtty.dev/v1", models: ["claude-sonnet-4", "gpt-5"] },
]

export interface LocalProviderConfig {
  id: string
  name: string
  baseURL: string
  apiKey: string
  model: string
}

export interface LocalChatMessage {
  id: string
  role: "user" | "assistant" | "tool"
  text: string
  toolName?: string
  images?: string[]
}

export interface LocalSession {
  id: string
  title: string
  groupID: string | null
  messages: LocalChatMessage[]
  updated: number
}

export function stripHtml(raw: string): string {
  return raw
    .replace(/<[^>]+>/g, " ")
    .replace(/&amp;/g, "&")
    .replace(/&lt;/g, "<")
    .replace(/&gt;/g, ">")
    .replace(/&quot;/g, "\"")
    .replace(/&#39;/g, "'")
    .replace(/&nbsp;/g, " ")
    .replace(/\s+/g, " ")
    .trim()
}

export function extractBingResults(html: string): string[] {
  const blocks = html.match(/<li class="b_algo"[\s\S]*?<\/li>/g) ?? []
  const results: string[] = []
  for (const block of blocks.slice(0, 6)) {
    const link = block.match(/<a[^>]+href="(https?:\/\/[^"]+)"[^>]*>([\s\S]*?)<\/a>/)
    if (!link) continue
    const title = stripHtml(link[2])
    if (!title) continue
    const snippetMatch = block.match(/<p[^>]*>([\s\S]*?)<\/p>/)
    const snippet = snippetMatch ? stripHtml(snippetMatch[1]) : ""
    results.push(`- ${title}\n  ${link[1]}\n  ${snippet}`)
  }
  return results
}

import Foundation

/// A provider the app already knows how to reach. Picking one fills the URL and
/// a default model, so adding a service is either OAuth login or pasting a key.
struct LocalPreset: Identifiable, Sendable, Hashable {
    let id: String
    let name: String
    let baseURL: String
    let models: [String]
    let oauthKind: LocalProvider.AuthKind?

    init(id: String, name: String, baseURL: String, models: [String], oauthKind: LocalProvider.AuthKind? = nil) {
        self.id = id
        self.name = name
        self.baseURL = baseURL
        self.models = models
        self.oauthKind = oauthKind
    }

    var defaultModel: String { models.first ?? "" }
    var isOAuth: Bool { oauthKind != nil }
}

enum LocalPresets {
    static let all: [LocalPreset] = [
        LocalPreset(id: "github-copilot", name: "GitHub Copilot（OAuth）", baseURL: "https://api.githubcopilot.com",
                    models: ["gpt-4.1", "gpt-5.4", "claude-sonnet-4.5", "gemini-2.5-pro", "gpt-4o"],
                    oauthKind: .githubCopilotOAuth),
        LocalPreset(id: "openai-oauth", name: "ChatGPT Plus / Pro（OAuth）", baseURL: "https://chatgpt.com/backend-api/codex",
                    models: ["gpt-5.4", "gpt-5.3-codex", "gpt-5.1-codex-mini", "gpt-5.2", "gpt-5.1"],
                    oauthKind: .openaiOAuth),
        LocalPreset(id: "volcengine", name: "火山引擎", baseURL: "https://ark.cn-beijing.volces.com/api/v3",
                    models: ["deepseek-v4-1-flash-261017", "doubao-seed-2-1-pro-260915", "kimi-k3-1-pro-261024"]),
        LocalPreset(id: "zhipu", name: "智谱 GLM", baseURL: "https://open.bigmodel.cn/api/paas/v4",
                    models: ["glm-5.3", "glm-5.3-flash", "glm-4.6v"]),
        LocalPreset(id: "deepseek", name: "DeepSeek", baseURL: "https://api.deepseek.com/v1",
                    models: ["deepseek-chat", "deepseek-reasoner"]),
        LocalPreset(id: "openai", name: "OpenAI（API Key）", baseURL: "https://api.openai.com/v1",
                    models: ["gpt-5.1", "gpt-5.1-mini"]),
        LocalPreset(id: "moonshot", name: "月之暗面 Kimi", baseURL: "https://api.moonshot.cn/v1",
                    models: ["kimi-k2-turbo-preview"]),
        LocalPreset(id: "dashscope", name: "阿里云百炼", baseURL: "https://dashscope.aliyuncs.com/compatible-mode/v1",
                    models: ["qwen3-max", "qwen3-coder-plus"]),
        LocalPreset(id: "siliconflow", name: "硅基流动", baseURL: "https://api.siliconflow.cn/v1",
                    models: ["deepseek-ai/DeepSeek-V3.2"]),
        LocalPreset(id: "openrouter", name: "OpenRouter", baseURL: "https://openrouter.ai/api/v1",
                    models: ["anthropic/claude-sonnet-4.5"]),
    ]

    static var oauthPresets: [LocalPreset] { all.filter(\.isOAuth) }
    static func named(_ id: String) -> LocalPreset? { all.first { $0.id == id } }
}

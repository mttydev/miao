import Foundation

/// A provider the app already knows how to reach. Picking one fills the URL and
/// a default model, so adding a service is either OAuth login or pasting a key.
struct LocalPreset: Identifiable, Sendable, Hashable {
    let id: String
    let name: String
    let baseURL: String
    let models: [String]
    let oauthKind: LocalProvider.AuthKind?
    let catalogProviderID: String?

    init(
        id: String,
        name: String,
        baseURL: String,
        models: [String],
        oauthKind: LocalProvider.AuthKind? = nil,
        catalogProviderID: String? = nil
    ) {
        self.id = id
        self.name = name
        self.baseURL = baseURL
        self.models = models
        self.oauthKind = oauthKind
        self.catalogProviderID = catalogProviderID
    }

    var defaultModel: String { models.first ?? "" }
    var isOAuth: Bool { oauthKind != nil }
}

enum LocalPresets {
    static let all: [LocalPreset] = [
        LocalPreset(
            id: "github-copilot",
            name: "GitHub Copilot（OAuth）",
            baseURL: "https://api.githubcopilot.com",
            models: [
                "gpt-6.2-astra", "gpt-6.2-sol", "gemini-4-neon", "claude-fable-5.2",
                "gpt-6.1-terra", "gemini-4-hydrogen", "gpt-5.4", "gpt-4.1",
            ],
            oauthKind: .githubCopilotOAuth,
            catalogProviderID: "github-copilot"
        ),
        LocalPreset(
            id: "openai-oauth",
            name: "ChatGPT Plus / Pro（OAuth）",
            baseURL: "https://chatgpt.com/backend-api/codex",
            models: [
                "gpt-6.3-astra", "gpt-6.2-astra", "gpt-6.2-sol", "gpt-6.1-terra",
                "gpt-6.1-sol", "gpt-6-sol", "gpt-5.4", "gpt-5.3-codex", "gpt-5.1-codex-mini",
            ],
            oauthKind: .openaiOAuth,
            catalogProviderID: "openai"
        ),
        LocalPreset(
            id: "commandcode",
            name: "Command Code（OAuth）",
            baseURL: "https://api.commandcode.ai/provider/v1",
            models: [],
            oauthKind: .commandCodeOAuth,
            catalogProviderID: nil
        ),
        LocalPreset(
            id: "miao-cn",
            name: "miao.biz（官方人民币钱包）",
            baseURL: "https://miao.biz/v1",
            models: [
                "deepseek-v4-1-flash-261214",
                "deepseek-v4.1-flash",
                "deepseek-v4-1-flash-261017",
            ],
            catalogProviderID: nil
        ),
        LocalPreset(
            id: "volcengine",
            name: "火山引擎",
            baseURL: "https://ark.cn-beijing.volces.com/api/v3",
            models: [
                "deepseek-v4-1-flash-261214",
                "doubao-seed-2-2-turbo-261215",
                "glm-5-4-261123",
                "kimi-k3-1-pro-261024",
                "deepseek-v4-1-flash-261017",
                "doubao-seed-2-1-pro-260915",
            ],
            catalogProviderID: "volcengine"
        ),
        LocalPreset(
            id: "zhipu",
            name: "智谱 GLM",
            baseURL: "https://open.bigmodel.cn/api/paas/v4",
            models: ["glm-5.4", "glm-5.3", "glm-5.3-flash", "glm-5.3-flashx"],
            catalogProviderID: "zhipuai"
        ),
        LocalPreset(
            id: "deepseek",
            name: "DeepSeek",
            baseURL: "https://api.deepseek.com/v1",
            models: ["deepseek-v4-pro", "deepseek-v4-flash", "deepseek-chat", "deepseek-reasoner"],
            catalogProviderID: "deepseek"
        ),
        LocalPreset(
            id: "openai",
            name: "OpenAI（API Key）",
            baseURL: "https://api.openai.com/v1",
            models: [
                "gpt-6.3-astra", "gpt-6.2-astra", "gpt-6.2-sol", "gpt-6.1-terra",
                "gpt-6.1-sol", "gpt-6-sol", "gpt-5.4",
            ],
            catalogProviderID: "openai"
        ),
        LocalPreset(
            id: "moonshot",
            name: "月之暗面 Kimi",
            baseURL: "https://api.moonshot.cn/v1",
            models: ["kimi-k3.1-pro", "kimi-k3.1-pro-highspeed", "kimi-k3"],
            catalogProviderID: "moonshotai"
        ),
        LocalPreset(
            id: "dashscope",
            name: "阿里云百炼",
            baseURL: "https://dashscope.aliyuncs.com/compatible-mode/v1",
            models: ["qwen4-max", "qwen4-35b-a3b", "qwen3.8-omni-flash"],
            catalogProviderID: "alibaba"
        ),
        LocalPreset(
            id: "siliconflow",
            name: "硅基流动",
            baseURL: "https://api.siliconflow.cn/v1",
            models: ["deepseek-ai/DeepSeek-V4-Pro-0813", "zai-org/GLM-5.3", "moonshotai/Kimi-K3"],
            catalogProviderID: "siliconflow"
        ),
        LocalPreset(
            id: "openrouter",
            name: "OpenRouter",
            baseURL: "https://openrouter.ai/api/v1",
            models: ["openai/gpt-6.3-astra", "qwen/qwen4-35b-a3b", "minimax/minimax-m4"],
            catalogProviderID: "openrouter"
        ),
    ]

    static var oauthPresets: [LocalPreset] { all.filter(\.isOAuth) }
    static func named(_ id: String) -> LocalPreset? { all.first { $0.id == id } }

    static func matching(provider: LocalProvider) -> LocalPreset? {
        if provider.authKind != .apiKey {
            if let byKind = all.first(where: { $0.oauthKind == provider.authKind }) {
                return byKind
            }
        }
        let url = provider.baseURL
            .trimmingCharacters(in: .whitespacesAndNewlines)
            .trimmingCharacters(in: CharacterSet(charactersIn: "/"))
        guard !url.isEmpty else { return nil }
        return all.first {
            $0.baseURL.trimmingCharacters(in: CharacterSet(charactersIn: "/"))
                .caseInsensitiveCompare(url) == .orderedSame
        }
    }

    static func catalogProviderID(for provider: LocalProvider) -> String? {
        if let preset = matching(provider: provider), let cid = preset.catalogProviderID {
            return cid
        }
        switch provider.authKind {
        case .githubCopilotOAuth: return "github-copilot"
        case .openaiOAuth: return "openai"
        case .commandCodeOAuth: return nil
        case .apiKey: return nil
        }
    }

    static let defaultModelNames: [String: String] = [
        "gpt-6.3-astra": "GPT-6.3 Astra",
        "gpt-6.2-astra": "GPT-6.2 Astra",
        "gpt-6.2-sol": "GPT-6.2 Sol",
        "gpt-6.1-terra": "GPT-6.1 Terra",
        "gpt-6.1-sol": "GPT-6.1 Sol",
        "gpt-6-sol": "GPT-6 Sol",
        "gpt-6-luna": "GPT-6 Luna",
        "gpt-6-astra": "GPT-6 Astra",
        "gpt-5.6": "GPT-5.6",
        "gpt-5.5": "GPT-5.5",
        "gpt-5.4": "GPT-5.4",
        "gpt-5.3-codex": "GPT-5.3 Codex",
        "gpt-5.2": "GPT-5.2",
        "gpt-5.1": "GPT-5.1",
        "gpt-5.1-codex-mini": "GPT-5.1 Codex Mini",
        "gpt-4.1": "GPT-4.1",
        "gpt-4o": "GPT-4o",
        "gemini-4-neon": "Gemini 4 Neon",
        "gemini-4-hydrogen": "Gemini 4 Hydrogen",
        "gemini-4-carbon": "Gemini 4 Carbon",
        "gemini-4-argon": "Gemini 4 Argon",
        "gemini-3.8-flash": "Gemini 3.8 Flash",
        "gemini-3.7-flash": "Gemini 3.7 Flash",
        "gemini-3.5-flash-lite": "Gemini 3.5 Flash Lite",
        "gemini-2.5-pro": "Gemini 2.5 Pro",
        "claude-fable-5.2": "Claude Fable 5.2",
        "claude-opus-5.5": "Claude Opus 5.5",
        "claude-sonnet-5.5": "Claude Sonnet 5.5",
        "claude-sonnet-4.5": "Claude Sonnet 4.5",
        "mai-code-2": "MAI Code 2",
        "mai-code-2-flash": "MAI Code 2 Flash",
        "deepseek-v4-pro": "DeepSeek V4 Pro",
        "deepseek-v4-flash": "DeepSeek V4 Flash",
        "deepseek-v4-1-flash-261214": "DeepSeek V4.1 Flash 1214",
        "deepseek-v4.1-flash": "DeepSeek V4.1 Flash",
        "deepseek-v4-1-flash-economy-261214": "DeepSeek V4.1 Flash 1214 Economy",
        "deepseek-v4-1-flash-261017": "DeepSeek V4.1 Flash 1017",
        "doubao-seed-2-2-turbo-261215": "Seed 2.2 Turbo",
        "coze-2-2-turbo-261215": "Coze 2.2 Turbo",
        "doubao-seed-2-1-pro-260915": "Seed 2.1 Pro",
        "glm-5-4-261123": "GLM-5.4",
        "kimi-k3-1-pro-261024": "Kimi K3.1 Pro",
        "deepseek-v4-flash-vision-exp": "DeepSeek V4 Flash Vision Exp",
        "deepseek-chat": "DeepSeek Chat",
        "deepseek-reasoner": "DeepSeek Reasoner",
        "glm-5.4": "GLM-5.4",
        "glm-5.3": "GLM-5.3",
        "glm-5.3-flash": "GLM-5.3-Flash",
        "glm-5.3-flashx": "GLM-5.3-FlashX",
        "kimi-k3.1-pro": "Kimi K3.1 Pro",
        "kimi-k3.1-pro-highspeed": "Kimi K3.1 Pro Highspeed",
        "kimi-k3": "Kimi K3",
        "qwen4-max": "Qwen4 Max",
        "qwen4-35b-a3b": "Qwen4 35B-A3B",
        "qwen3.8-omni-flash": "Qwen3.8 Omni Flash",
        "openai/gpt-6.3-astra": "GPT-6.3 Astra",
        "qwen/qwen4-35b-a3b": "Qwen4 35B-A3B",
        "minimax/minimax-m4": "MiniMax-M4",
        "deepseek-ai/DeepSeek-V4-Pro-0813": "DeepSeek V4 Pro 0813",
        "zai-org/GLM-5.3": "GLM-5.3",
        "moonshotai/Kimi-K3": "Kimi K3",
    ]

    static func fallbackDisplayName(for modelID: String) -> String {
        let trimmed = modelID.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return "" }
        if let exact = defaultModelNames[trimmed] ?? defaultModelNames[trimmed.lowercased()] {
            return exact
        }
        let leaf = trimmed.split(separator: "/").last.map(String.init) ?? trimmed
        if let exactLeaf = defaultModelNames[leaf] ?? defaultModelNames[leaf.lowercased()] {
            return exactLeaf
        }
        let tokens = leaf.split(separator: "-").map { raw -> String in
            let s = String(raw)
            let low = s.lowercased()
            switch low {
            case "gpt": return "GPT"
            case "glm": return "GLM"
            case "mai": return "MAI"
            case "deepseek": return "DeepSeek"
            case "qwen": return "Qwen"
            case "codex": return "Codex"
            case "pro": return "Pro"
            case "mini": return "Mini"
            case "max": return "Max"
            case "flash": return "Flash"
            case "lite": return "Lite"
            case "highspeed": return "Highspeed"
            case "exp": return "Exp"
            default:
                guard let first = s.first else { return s }
                if first.isNumber { return s }
                return first.uppercased() + s.dropFirst()
            }
        }
        // Keep GPT-6.2 / GLM-5.4 hyphen style when the second token starts with a digit
        var result: [String] = []
        for token in tokens {
            if let prev = result.last,
               (prev == "GPT" || prev == "GLM"),
               token.first?.isNumber == true {
                result[result.count - 1] = "\(prev)-\(token)"
            } else {
                result.append(token)
            }
        }
        return result.joined(separator: " ")
    }
}

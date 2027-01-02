package dev.miao.app.local

import dev.miao.core.CanonicalJson
import dev.miao.core.JsonValue
import java.util.Locale
import java.util.UUID

data class LocalProvider(
    val id: String = UUID.randomUUID().toString(),
    val name: String = "",
    val baseURL: String = "",
    val apiKey: String = "",
    val model: String = "",
    val authKind: AuthKind = AuthKind.ApiKey,
    val oauthRefreshToken: String = "",
    val oauthExpiresAt: Long = 0L,
    val oauthAccountID: String = "",
    val oauthProjectID: String = "",
    val availableModels: List<String> = emptyList(),
    val modelNames: Map<String, String> = emptyMap(),
    val reasoningEffort: String = "",
    val serviceTier: String = "",
    val modelReasoningEfforts: Map<String, List<String>> = emptyMap(),
) {
    enum class AuthKind(val wire: String) {
        ApiKey("apiKey"),
        GithubCopilotOAuth("githubCopilotOAuth"),
        OpenaiOAuth("openaiOAuth"),
        CommandCodeOAuth("commandCodeOAuth"),
        ;

        companion object {
            fun fromWire(value: String?): AuthKind =
                entries.firstOrNull { it.wire == value } ?: ApiKey
        }
    }

    val isOAuth: Boolean get() = authKind != AuthKind.ApiKey

    val ready: Boolean
        get() = apiKey.isNotBlank() && model.isNotBlank() && (isOAuth || baseURL.isNotBlank())

    fun toJson(): JsonValue = JsonValue.obj(
        "id" to JsonValue.of(id),
        "name" to JsonValue.of(name),
        "baseURL" to JsonValue.of(baseURL),
        "apiKey" to JsonValue.of(apiKey),
        "model" to JsonValue.of(model),
        "authKind" to JsonValue.of(authKind.wire),
        "oauthRefreshToken" to JsonValue.of(oauthRefreshToken),
        "oauthExpiresAt" to JsonValue.of(oauthExpiresAt),
        "oauthAccountID" to JsonValue.of(oauthAccountID),
        "oauthProjectID" to JsonValue.of(oauthProjectID),
        "availableModels" to JsonValue.Arr(availableModels.map { JsonValue.of(it) }),
        "modelNames" to JsonValue.Obj(modelNames.mapValues { (_, v) -> JsonValue.of(v) }),
        "reasoningEffort" to JsonValue.of(reasoningEffort),
        "serviceTier" to JsonValue.of(serviceTier),
        "modelReasoningEfforts" to JsonValue.Obj(
            modelReasoningEfforts.mapValues { (_, list) -> JsonValue.Arr(list.map { JsonValue.of(it) }) },
        ),
    )

    companion object {
        fun fromJson(value: JsonValue): LocalProvider {
            val namesMap = (value["modelNames"] as? JsonValue.Obj)?.entries
                ?.mapNotNull { (k, v) -> v.string?.let { k to it } }
                ?.toMap()
                ?: emptyMap()
            val effortsMap = (value["modelReasoningEfforts"] as? JsonValue.Obj)?.entries
                ?.mapNotNull { (k, v) ->
                    val arr = v.array ?: return@mapNotNull null
                    val levels = arr.mapNotNull { it.string?.takeIf(String::isNotBlank) }
                    k to levels
                }
                ?.toMap()
                ?: emptyMap()
            return LocalProvider(
                id = value["id"]?.string ?: UUID.randomUUID().toString(),
                name = value["name"]?.string ?: "",
                baseURL = value["baseURL"]?.string ?: "",
                apiKey = value["apiKey"]?.string ?: "",
                model = value["model"]?.string ?: "",
                authKind = AuthKind.fromWire(value["authKind"]?.string),
                oauthRefreshToken = value["oauthRefreshToken"]?.string ?: "",
                oauthExpiresAt = value["oauthExpiresAt"]?.long ?: 0L,
                oauthAccountID = value["oauthAccountID"]?.string ?: "",
                oauthProjectID = value["oauthProjectID"]?.string ?: "",
                availableModels = (value["availableModels"]?.array ?: emptyList()).mapNotNull { it.string },
                modelNames = namesMap,
                reasoningEffort = value["reasoningEffort"]?.string ?: "",
                serviceTier = value["serviceTier"]?.string ?: "",
                modelReasoningEfforts = effortsMap,
            )
        }
    }
}

data class LocalCatalogModel(
    val id: String,
    val name: String,
    val releaseDate: String,
) {
    fun toJson(): JsonValue = JsonValue.obj(
        "id" to JsonValue.of(id),
        "name" to JsonValue.of(name),
        "releaseDate" to JsonValue.of(releaseDate),
    )

    companion object {
        fun fromJson(value: JsonValue): LocalCatalogModel? {
            val id = value["id"]?.string?.takeIf { it.isNotBlank() } ?: return null
            val name = value["name"]?.string?.takeIf { it.isNotBlank() } ?: LocalPresets.fallbackDisplayName(id)
            val releaseDate = value["releaseDate"]?.string ?: ""
            return LocalCatalogModel(id = id, name = name, releaseDate = releaseDate)
        }
    }
}

data class LocalMessage(
    val id: String = UUID.randomUUID().toString(),
    val role: Role,
    val text: String,
    val toolName: String? = null,
    val images: List<String> = emptyList(),
    val files: List<String> = emptyList(),
    val modelImages: List<String> = emptyList(),
    val attachmentContext: String? = null,
    val createdAtMs: Long? = null,
) {
    enum class Role(val wire: String) {
        User("user"),
        Assistant("assistant"),
        Tool("tool"),
        ;

        companion object {
            fun fromWire(value: String): Role? = entries.firstOrNull { it.wire == value }
        }
    }

    val wireText: String
        get() {
            val extra = attachmentContext?.trim().orEmpty()
            if (extra.isEmpty()) return text
            return if (text.isBlank()) extra else "$text\n\n$extra"
        }

    val allWireImages: List<String>
        get() = if (modelImages.isEmpty()) images else images + modelImages

    fun toJson(): JsonValue = JsonValue.obj(
        "id" to JsonValue.of(id),
        "role" to JsonValue.of(role.wire),
        "text" to JsonValue.of(text),
        "toolName" to (toolName?.let { JsonValue.of(it) } ?: JsonValue.Null),
        "images" to JsonValue.Arr(images.map { JsonValue.of(it) }),
        "files" to JsonValue.Arr(files.map { JsonValue.of(it) }),
        "modelImages" to JsonValue.Arr(modelImages.map { JsonValue.of(it) }),
        "attachmentContext" to (attachmentContext?.let { JsonValue.of(it) } ?: JsonValue.Null),
        "createdAtMs" to (createdAtMs?.let { JsonValue.of(it) } ?: JsonValue.Null),
    )

    companion object {
        fun fromJson(value: JsonValue): LocalMessage? {
            val role = Role.fromWire(value["role"]?.string ?: return null) ?: return null
            return LocalMessage(
                id = value["id"]?.string ?: UUID.randomUUID().toString(),
                role = role,
                text = value["text"]?.string ?: "",
                toolName = value["toolName"]?.string,
                images = (value["images"]?.array ?: emptyList()).mapNotNull { it.string },
                files = (value["files"]?.array ?: emptyList()).mapNotNull { it.string },
                modelImages = (value["modelImages"]?.array ?: emptyList()).mapNotNull { it.string },
                attachmentContext = value["attachmentContext"]?.string?.takeIf { it.isNotBlank() },
                createdAtMs = value["createdAtMs"]?.long?.takeIf { it > 0L },
            )
        }
    }
}

data class LocalDraftAttachment(
    val id: String = UUID.randomUUID().toString(),
    val kind: Kind,
    val name: String,
    val imageBase64: String? = null,
    val modelImages: List<String> = emptyList(),
    val workspacePath: String? = null,
    val extractedText: String? = null,
    val sizeBytes: Long = 0L,
) {
    enum class Kind { Image, Video, File }
}

data class LocalRewindDraft(
    val text: String,
    val attachments: List<LocalDraftAttachment> = emptyList(),
)

data class LocalSessionGroup(
    val id: String = UUID.randomUUID().toString(),
    val name: String,
) {
    fun toJson(): JsonValue = JsonValue.obj("id" to JsonValue.of(id), "name" to JsonValue.of(name))

    companion object {
        fun fromJson(value: JsonValue): LocalSessionGroup? {
            val id = value["id"]?.string ?: return null
            val name = value["name"]?.string ?: return null
            return LocalSessionGroup(id = id, name = name)
        }
    }
}

data class LocalSession(
    val id: String = UUID.randomUUID().toString(),
    val title: String = "",
    val messages: List<LocalMessage> = emptyList(),
    val updated: Long = System.currentTimeMillis(),
    val groupID: String? = null,
    val created: Long? = null,
    val lastInputAt: Long? = null,
    val archivedAt: Long? = null,
) {
    val effectiveCreated: Long get() = created ?: updated
    val effectiveLastInput: Long get() = lastInputAt ?: updated
    val isArchived: Boolean get() = archivedAt != null

    fun toJson(): JsonValue = JsonValue.obj(
        "id" to JsonValue.of(id),
        "title" to JsonValue.of(title),
        "messages" to JsonValue.Arr(messages.map { it.toJson() }),
        "updated" to JsonValue.of(updated),
        "groupID" to (groupID?.let { JsonValue.of(it) } ?: JsonValue.Null),
        "created" to (created?.let { JsonValue.of(it) } ?: JsonValue.Null),
        "lastInputAt" to (lastInputAt?.let { JsonValue.of(it) } ?: JsonValue.Null),
        "archivedAt" to (archivedAt?.let { JsonValue.of(it) } ?: JsonValue.Null),
    )

    companion object {
        fun fromJson(value: JsonValue): LocalSession? {
            val id = value["id"]?.string ?: return null
            return LocalSession(
                id = id,
                title = value["title"]?.string ?: "",
                messages = (value["messages"]?.array ?: emptyList()).mapNotNull { LocalMessage.fromJson(it) },
                updated = value["updated"]?.long ?: 0L,
                groupID = value["groupID"]?.string?.takeIf { it.isNotBlank() },
                created = value["created"]?.long,
                lastInputAt = value["lastInputAt"]?.long,
                archivedAt = value["archivedAt"]?.takeUnless { it == JsonValue.Null }?.long,
            )
        }

        fun listJson(sessions: List<LocalSession>): ByteArray =
            CanonicalJson.encodeBytes(JsonValue.Arr(sessions.map { it.toJson() }))
    }
}

data class LocalPreset(
    val id: String,
    val name: String,
    val baseURL: String,
    val models: List<String>,
    val oauthKind: LocalProvider.AuthKind? = null,
    val catalogProviderID: String? = null,
) {
    val defaultModel: String get() = models.firstOrNull() ?: ""
    val isOAuth: Boolean get() = oauthKind != null
}

object LocalPresets {
    val all = listOf(
        LocalPreset(
            id = "github-copilot",
            name = "GitHub Copilot（OAuth）",
            baseURL = "https://api.githubcopilot.com",
            models = listOf(
                "gpt-6.2-astra", "gpt-6.2-sol", "gemini-4-neon", "claude-fable-5.2",
                "gpt-6.1-terra", "gemini-4-hydrogen", "gpt-5.4", "gpt-4.1",
            ),
            oauthKind = LocalProvider.AuthKind.GithubCopilotOAuth,
            catalogProviderID = "github-copilot",
        ),
        LocalPreset(
            id = "openai-oauth",
            name = "ChatGPT Plus / Pro（OAuth）",
            baseURL = "https://chatgpt.com/backend-api/codex",
            models = listOf(
                "gpt-6.3-astra", "gpt-6.2-astra", "gpt-6.2-sol", "gpt-6.1-terra",
                "gpt-6.1-sol", "gpt-6-sol", "gpt-5.4", "gpt-5.3-codex", "gpt-5.1-codex-mini",
            ),
            oauthKind = LocalProvider.AuthKind.OpenaiOAuth,
            catalogProviderID = "openai",
        ),
        LocalPreset(
            id = "commandcode",
            name = "Command Code（OAuth）",
            baseURL = "https://api.commandcode.ai/provider/v1",
            models = emptyList(),
            oauthKind = LocalProvider.AuthKind.CommandCodeOAuth,
            catalogProviderID = null,
        ),
        LocalPreset(
            id = "miao-cn",
            name = "miao.biz（官方人民币钱包）",
            baseURL = "https://miao.biz/v1",
            models = listOf(
                "deepseek-v4-1-flash-261214",
                "deepseek-v4-pro",
                "deepseek-v4.1-flash",
                "deepseek-v4-1-flash-261017",
            ),
            catalogProviderID = null,
        ),
        LocalPreset(
            id = "volcengine",
            name = "火山引擎",
            baseURL = "https://ark.cn-beijing.volces.com/api/v3",
            models = listOf(
                "deepseek-v4-1-flash-261214",
                "doubao-seed-2-2-turbo-261215",
                "glm-5-4-261123",
                "kimi-k3-1-pro-261024",
                "deepseek-v4-1-flash-261017",
                "doubao-seed-2-1-pro-260915",
            ),
            catalogProviderID = "volcengine",
        ),
        LocalPreset(
            id = "zhipu",
            name = "智谱 GLM",
            baseURL = "https://open.bigmodel.cn/api/paas/v4",
            models = listOf("glm-5.4", "glm-5.3", "glm-5.3-flash", "glm-5.3-flashx"),
            catalogProviderID = "zhipuai",
        ),
        LocalPreset(
            id = "deepseek",
            name = "DeepSeek",
            baseURL = "https://api.deepseek.com/v1",
            models = listOf("deepseek-v4-pro", "deepseek-v4-flash", "deepseek-chat", "deepseek-reasoner"),
            catalogProviderID = "deepseek",
        ),
        LocalPreset(
            id = "openai",
            name = "OpenAI（API Key）",
            baseURL = "https://api.openai.com/v1",
            models = listOf(
                "gpt-6.3-astra", "gpt-6.2-astra", "gpt-6.2-sol", "gpt-6.1-terra",
                "gpt-6.1-sol", "gpt-6-sol", "gpt-5.4",
            ),
            catalogProviderID = "openai",
        ),
        LocalPreset(
            id = "moonshot",
            name = "月之暗面 Kimi",
            baseURL = "https://api.moonshot.cn/v1",
            models = listOf("kimi-k3.1-pro", "kimi-k3.1-pro-highspeed", "kimi-k3"),
            catalogProviderID = "moonshotai",
        ),
        LocalPreset(
            id = "dashscope",
            name = "阿里云百炼",
            baseURL = "https://dashscope.aliyuncs.com/compatible-mode/v1",
            models = listOf("qwen4-max", "qwen4-35b-a3b", "qwen3.8-omni-flash"),
            catalogProviderID = "alibaba",
        ),
        LocalPreset(
            id = "siliconflow",
            name = "硅基流动",
            baseURL = "https://api.siliconflow.cn/v1",
            models = listOf("deepseek-ai/DeepSeek-V4-Pro-0813", "zai-org/GLM-5.3", "moonshotai/Kimi-K3"),
            catalogProviderID = "siliconflow",
        ),
        LocalPreset(
            id = "openrouter",
            name = "OpenRouter",
            baseURL = "https://openrouter.ai/api/v1",
            models = listOf("openai/gpt-6.3-astra", "qwen/qwen4-35b-a3b", "minimax/minimax-m4"),
            catalogProviderID = "openrouter",
        ),
    )

    val oauthPresets: List<LocalPreset> get() = all.filter { it.isOAuth }
    val apiKeyPresets: List<LocalPreset> get() = all.filterNot { it.isOAuth }

    fun named(id: String): LocalPreset? = all.firstOrNull { it.id == id }

    fun matching(provider: LocalProvider): LocalPreset? {
        if (provider.authKind != LocalProvider.AuthKind.ApiKey) {
            all.firstOrNull { it.oauthKind == provider.authKind }?.let { return it }
        }
        val url = provider.baseURL.trim().trimEnd('/')
        if (url.isEmpty()) return null
        return all.firstOrNull { it.baseURL.trimEnd('/').equals(url, ignoreCase = true) }
    }

    fun catalogProviderID(provider: LocalProvider): String? {
        matching(provider)?.catalogProviderID?.let { return it }
        return when (provider.authKind) {
            LocalProvider.AuthKind.GithubCopilotOAuth -> "github-copilot"
            LocalProvider.AuthKind.OpenaiOAuth -> "openai"
            LocalProvider.AuthKind.CommandCodeOAuth -> null
            LocalProvider.AuthKind.ApiKey -> null
        }
    }

    val defaultModelNames: Map<String, String> = mapOf(
        "gpt-6.3-astra" to "GPT-6.3 Astra",
        "gpt-6.2-astra" to "GPT-6.2 Astra",
        "gpt-6.2-sol" to "GPT-6.2 Sol",
        "gpt-6.1-terra" to "GPT-6.1 Terra",
        "gpt-6.1-sol" to "GPT-6.1 Sol",
        "gpt-6-sol" to "GPT-6 Sol",
        "gpt-6-luna" to "GPT-6 Luna",
        "gpt-6-astra" to "GPT-6 Astra",
        "gpt-5.6" to "GPT-5.6",
        "gpt-5.5" to "GPT-5.5",
        "gpt-5.4" to "GPT-5.4",
        "gpt-5.3-codex" to "GPT-5.3 Codex",
        "gpt-5.2" to "GPT-5.2",
        "gpt-5.1" to "GPT-5.1",
        "gpt-5.1-codex-mini" to "GPT-5.1 Codex Mini",
        "gpt-4.1" to "GPT-4.1",
        "gpt-4o" to "GPT-4o",
        "gemini-4-neon" to "Gemini 4 Neon",
        "gemini-4-hydrogen" to "Gemini 4 Hydrogen",
        "gemini-4-carbon" to "Gemini 4 Carbon",
        "gemini-4-argon" to "Gemini 4 Argon",
        "gemini-3.8-flash" to "Gemini 3.8 Flash",
        "gemini-3.7-flash" to "Gemini 3.7 Flash",
        "gemini-3.5-flash-lite" to "Gemini 3.5 Flash Lite",
        "gemini-2.5-pro" to "Gemini 2.5 Pro",
        "claude-fable-5.2" to "Claude Fable 5.2",
        "claude-opus-5.5" to "Claude Opus 5.5",
        "claude-sonnet-5.5" to "Claude Sonnet 5.5",
        "claude-sonnet-4.5" to "Claude Sonnet 4.5",
        "mai-code-2" to "MAI Code 2",
        "mai-code-2-flash" to "MAI Code 2 Flash",
        "deepseek-v4-pro" to "DeepSeek V4 Pro",
        "deepseek-v4-pro-ga-260813" to "DeepSeek V4 Pro",
        "deepseek-v4-flash" to "DeepSeek V4 Flash",
        "deepseek-v4-1-flash-261214" to "DeepSeek V4.1 Flash 1214",
        "deepseek-v4-1-flash-economy-261214" to "DeepSeek V4.1 Flash 1214 Economy",
        "deepseek-v4.1-flash" to "DeepSeek V4.1 Flash",
        "deepseek-v4-1-flash-261017" to "DeepSeek V4.1 Flash 1017",
        "doubao-seed-2-2-turbo-261215" to "Seed 2.2 Turbo",
        "coze-2-2-turbo-261215" to "Coze 2.2 Turbo",
        "doubao-seed-2-1-pro-260915" to "Seed 2.1 Pro",
        "glm-5-4-261123" to "GLM-5.4",
        "kimi-k3-1-pro-261024" to "Kimi K3.1 Pro",
        "deepseek-v4-flash-vision-exp" to "DeepSeek V4 Flash Vision Exp",
        "deepseek-chat" to "DeepSeek Chat",
        "deepseek-reasoner" to "DeepSeek Reasoner",
        "glm-5.4" to "GLM-5.4",
        "glm-5.3" to "GLM-5.3",
        "glm-5.3-flash" to "GLM-5.3-Flash",
        "glm-5.3-flashx" to "GLM-5.3-FlashX",
        "kimi-k3.1-pro" to "Kimi K3.1 Pro",
        "kimi-k3.1-pro-highspeed" to "Kimi K3.1 Pro Highspeed",
        "kimi-k3" to "Kimi K3",
        "qwen4-max" to "Qwen4 Max",
        "qwen4-35b-a3b" to "Qwen4 35B-A3B",
        "qwen3.8-omni-flash" to "Qwen3.8 Omni Flash",
        "openai/gpt-6.3-astra" to "GPT-6.3 Astra",
        "qwen/qwen4-35b-a3b" to "Qwen4 35B-A3B",
        "minimax/minimax-m4" to "MiniMax-M4",
        "deepseek-ai/DeepSeek-V4-Pro-0813" to "DeepSeek V4 Pro 0813",
        "zai-org/GLM-5.3" to "GLM-5.3",
        "moonshotai/Kimi-K3" to "Kimi K3",
    )

    fun fallbackDisplayName(modelID: String): String {
        val trimmed = modelID.trim()
        if (trimmed.isEmpty()) return ""
        defaultModelNames[trimmed]?.let { return it }
        defaultModelNames[trimmed.lowercase(Locale.ROOT)]?.let { return it }
        val leaf = trimmed.substringAfterLast('/')
        defaultModelNames[leaf]?.let { return it }
        defaultModelNames[leaf.lowercase(Locale.ROOT)]?.let { return it }
        val tokens = leaf.split('-').filter { it.isNotEmpty() }.map { s ->
            when (s.lowercase(Locale.ROOT)) {
                "gpt" -> "GPT"
                "glm" -> "GLM"
                "mai" -> "MAI"
                "deepseek" -> "DeepSeek"
                "qwen" -> "Qwen"
                "codex" -> "Codex"
                "pro" -> "Pro"
                "mini" -> "Mini"
                "max" -> "Max"
                "flash" -> "Flash"
                "lite" -> "Lite"
                "highspeed" -> "Highspeed"
                "exp" -> "Exp"
                else -> if (s.first().isDigit()) s else s.replaceFirstChar { it.uppercase(Locale.ROOT) }
            }
        }
        val result = mutableListOf<String>()
        for (token in tokens) {
            val prev = result.lastOrNull()
            if ((prev == "GPT" || prev == "GLM") && token.firstOrNull()?.isDigit() == true) {
                result[result.lastIndex] = "$prev-$token"
            } else {
                result += token
            }
        }
        return result.joinToString(" ")
    }
}

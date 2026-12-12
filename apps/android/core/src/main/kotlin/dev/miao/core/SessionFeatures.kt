package dev.miao.core

import kotlin.math.roundToInt

data class HostCapabilities(
    val protocolVersion: Int,
    val features: Set<String>,
    val commands: List<Command>,
    val maxPromptCharacters: Int?,
    val maxAttachmentBytes: Int?,
    val maxUploadBytes: Long?,
) {
    data class Command(val name: String, val description: String)

    fun supports(feature: String): Boolean = features.contains(feature)

    val supportsAttachments: Boolean
        get() = supports("attachments") || supports("prompt.attachments") || (maxAttachmentBytes ?: 0) > 0 || (maxUploadBytes ?: 0L) > 0L

    val supportsCommands: Boolean
        get() = supports("commands") || commands.isNotEmpty()

    val supportsFileSearch: Boolean
        get() = supports("fsBrowse") || supports("fs.list") || supports("fileSearch") || supports("file-search") || supports("file.search")

    val supportsSessionActivity: Boolean
        get() = supports("sessionActivity") || supports("session-activity") || supports("session.activity")

    companion object {
        val LEGACY = HostCapabilities(
            protocolVersion = 1,
            features = emptySet(),
            commands = emptyList(),
            maxPromptCharacters = null,
            maxAttachmentBytes = null,
            maxUploadBytes = null,
        )

        fun parse(value: JsonValue): HostCapabilities {
            val obj = value.objectMap ?: return LEGACY
            val version = (obj["protocol"]?.long ?: obj["protocolVersion"]?.long)?.toInt() ?: 1
            val features = buildSet {
                (obj["features"]?.array ?: emptyList()).mapNotNull { it.string }.forEach { add(it) }
                (obj["capabilities"]?.array ?: emptyList()).mapNotNull { it.string }.forEach { add(it) }
                for ((key, entry) in obj) {
                    if (entry.bool == true) add(key)
                }
            }
            val commands = (obj["commands"]?.array ?: emptyList()).mapNotNull { entry ->
                val rawString = entry.string?.trim()
                if (!rawString.isNullOrEmpty()) {
                    Command(rawString, "")
                } else {
                    val name = entry["name"]?.string?.trim().orEmpty()
                    if (name.isEmpty()) null else Command(name, entry["description"]?.string?.trim().orEmpty())
                }
            }
            val promptLimit = (obj["maxPromptCharacters"]?.long ?: obj["promptMaxCharacters"]?.long ?: obj["maxPrompt"]?.long)?.toInt()?.takeIf { it > 0 }
            val attachmentLimit = (obj["maxAttachmentBytes"]?.long ?: obj["attachmentMaxBytes"]?.long)?.toInt()?.takeIf { it > 0 }
            val uploadLimit = obj["maxUploadBytes"]?.long?.takeIf { it > 0L }
            return HostCapabilities(
                protocolVersion = version,
                features = features,
                commands = commands,
                maxPromptCharacters = promptLimit,
                maxAttachmentBytes = attachmentLimit,
                maxUploadBytes = uploadLimit,
            )
        }
    }
}

data class UsageWindowItem(
    val id: String,
    val label: String,
    val remainingPercent: Double?,
    val usedPercent: Double?,
    val valueText: String,
    val resetText: String?,
    val detail: String?,
) {
    val progressFraction: Float
        get() = when {
            remainingPercent != null -> (remainingPercent / 100.0).coerceIn(0.0, 1.0).toFloat()
            usedPercent != null -> ((100.0 - usedPercent) / 100.0).coerceIn(0.0, 1.0).toFloat()
            else -> 0f
        }

    val isWarning: Boolean
        get() = remainingPercent != null && remainingPercent <= 20.0 && remainingPercent > 5.0

    val isCritical: Boolean
        get() = remainingPercent != null && remainingPercent <= 5.0
}

data class UsageMetricItem(val id: String, val label: String, val value: String)

data class CommandInspectionResult(
    val command: String,
    val title: String,
    val subtitle: String?,
    val windows: List<UsageWindowItem>,
    val metrics: List<UsageMetricItem>,
    val rawText: String?,
) {
    companion object {
        fun parse(value: JsonValue, fallbackCommand: String): CommandInspectionResult {
            val command = value["command"]?.string ?: fallbackCommand
            val title = value["title"]?.string ?: "智能体使用限额"
            val subtitle = value["subtitle"]?.string
            val windows = (value["windows"]?.array ?: emptyList()).mapIndexedNotNull { index, entry ->
                val label = entry["label"]?.string?.takeIf { it.isNotEmpty() } ?: return@mapIndexedNotNull null
                val remaining = entry["remainingPercent"]?.number
                val used = entry["usedPercent"]?.number
                val valueText = entry["valueText"]?.string
                    ?: remaining?.let { "剩余 ${it.roundToInt()}%" }
                    ?: used?.let { "已用 ${it.roundToInt()}%" }
                    ?: ""
                UsageWindowItem(
                    id = "$index-$label",
                    label = label,
                    remainingPercent = remaining,
                    usedPercent = used,
                    valueText = valueText,
                    resetText = entry["resetText"]?.string,
                    detail = entry["detail"]?.string,
                )
            }
            val metrics = (value["metrics"]?.array ?: emptyList()).mapIndexedNotNull { index, entry ->
                val label = entry["label"]?.string?.takeIf { it.isNotEmpty() } ?: return@mapIndexedNotNull null
                val text = entry["value"]?.string?.takeIf { it.isNotEmpty() } ?: return@mapIndexedNotNull null
                UsageMetricItem(id = "$index-$label", label = label, value = text)
            }
            val rawText = value["rawText"]?.string?.trim()?.takeIf { it.isNotEmpty() }
            return CommandInspectionResult(
                command = command,
                title = title,
                subtitle = subtitle,
                windows = windows,
                metrics = metrics,
                rawText = rawText,
            )
        }
    }
}

data class RuntimeInfo(
    val id: String,
    val kind: String,
    val label: String,
    val canSwitchModel: Boolean = true,
    val canSwitchAgent: Boolean = true,
    val modeLabel: String? = null,
    val modeDescription: String? = null,
)

data class RemoteAgentOption(
    val name: String,
    val description: String = "",
    val label: String? = null,
) {
    val id: String get() = name
    val displayLabel: String
        get() = when (name.lowercase()) {
            "skip-permissions" -> "跳过权限 (skip)"
            "build" -> "执行 (build)"
            "plan" -> "规划 (plan)"
            "auto" -> "自动 (auto)"
            "accept-edits" -> "自动编辑"
            "default" -> "默认"
            else -> label?.takeIf { it.isNotBlank() } ?: name
        }
}

data class RemoteModelOption(
    val providerID: String,
    val modelID: String,
    val name: String,
    val reasoning: Boolean = false,
    val variants: List<String> = emptyList(),
) {
    val key: String get() = "$providerID/$modelID"
}

data class SessionSelection(
    val runtime: RuntimeInfo?,
    val currentAgent: String?,
    val currentProviderID: String?,
    val currentModelID: String?,
    val agents: List<RemoteAgentOption>,
    val models: List<RemoteModelOption>,
    val currentModelName: String? = null,
    val currentVariant: String? = null,
) {
    val effectiveRuntimeID: String
        get() = runtime?.id ?: "miao"

    val statusTitle: String
        get() = when (effectiveRuntimeID) {
            "terminal" -> "当前在 mtty 终端内"
            "agy" -> "当前在 agy 中"
            "codex" -> "当前在 codex 中"
            "claude" -> "当前在 claude 中"
            "gemini" -> "当前在 gemini 中"
            "miao" -> "当前在 miao 中"
            else -> "当前在 ${runtime?.label ?: effectiveRuntimeID} 中"
        }

    val statusHint: String?
        get() {
            if (effectiveRuntimeID == "terminal") return "输入 agy / codex / claude / miao 可启动 AI"
            val modelDisplay = currentModelName?.takeIf { it.isNotBlank() }
                ?: models.firstOrNull { it.modelID == currentModelID }?.name
                ?: currentModelID?.takeIf { it.isNotBlank() }
            val parts = buildList {
                if (!modelDisplay.isNullOrBlank()) add(modelDisplay)
                if (!currentVariant.isNullOrBlank()) add(currentVariant)
            }
            return parts.takeIf { it.isNotEmpty() }?.joinToString(" · ")
        }

    val modelPillLabel: String
        get() {
            if (effectiveRuntimeID == "terminal") return "终端模式"
            val modelDisplay = currentModelName?.takeIf { it.isNotBlank() }
                ?: models.firstOrNull { it.modelID == currentModelID }?.name
                ?: currentModelID?.takeIf { it.isNotBlank() }
            if (!modelDisplay.isNullOrBlank()) {
                return if (!currentVariant.isNullOrBlank()) "$modelDisplay · $currentVariant" else modelDisplay
            }
            return "配置模型"
        }

    val composerPlaceholder: String
        get() = when (effectiveRuntimeID) {
            "terminal" -> "当前在 mtty 终端内，输入命令…"
            "agy" -> "当前在 agy 中，输入消息…"
            "codex" -> "当前在 codex 中，输入消息…"
            "claude" -> "当前在 claude 中，输入消息…"
            "gemini" -> "当前在 gemini 中，输入消息…"
            "miao" -> "当前在 miao 中，输入消息…"
            else -> "输入消息…"
        }

    companion object {
        fun parse(value: JsonValue, isTerminalSession: Boolean = false): SessionSelection {
            val runtimeObj = value["runtime"]
            val runtime = runtimeObj?.let { r ->
                val id = r["id"]?.string ?: if (isTerminalSession) "terminal" else "miao"
                val kind = r["kind"]?.string ?: if (isTerminalSession) "terminal" else "miao"
                val label = r["name"]?.string ?: r["label"]?.string ?: id
                RuntimeInfo(
                    id = id,
                    kind = kind,
                    label = label,
                    canSwitchModel = r["canSwitchModel"]?.bool ?: (id != "terminal"),
                    canSwitchAgent = r["canSwitchAgent"]?.bool ?: (kind == "miao" || id == "agy"),
                    modeLabel = r["modeLabel"]?.string,
                    modeDescription = r["modeDescription"]?.string,
                )
            } ?: if (isTerminalSession) {
                RuntimeInfo(
                    id = "terminal",
                    kind = "terminal",
                    label = "终端 Shell",
                    canSwitchModel = false,
                    canSwitchAgent = false,
                )
            } else {
                null
            }
            val currentObj = value["current"]
            val currentAgent = currentObj?.get("agent")?.string ?: value["agent"]?.string
            val currentModelObj = currentObj?.get("model") ?: value["model"]
            val currentProviderID = currentObj?.get("providerID")?.string ?: currentModelObj?.get("providerID")?.string
            val currentModelID = currentObj?.get("modelID")?.string
                ?: currentModelObj?.get("modelID")?.string
                ?: currentModelObj?.get("id")?.string
            val currentModelName = currentObj?.get("modelName")?.string ?: currentModelObj?.get("name")?.string
            val currentVariant = currentObj?.get("variant")?.string ?: currentModelObj?.get("variant")?.string

            val agents = (value["agents"]?.array ?: emptyList()).mapNotNull { item ->
                val id = item["id"]?.string ?: item["name"]?.string ?: item.string ?: return@mapNotNull null
                val label = item["label"]?.string
                val desc = item["description"]?.string ?: ""
                RemoteAgentOption(name = id, description = desc, label = label)
            }
            val models = (value["models"]?.array ?: emptyList()).mapNotNull { item ->
                val modelID = item["id"]?.string ?: item["modelID"]?.string ?: return@mapNotNull null
                val providerID = item["providerID"]?.string ?: runtime?.id ?: ""
                val name = item["name"]?.string ?: modelID
                val variants = (item["variants"]?.array ?: emptyList()).mapNotNull { v ->
                    v["id"]?.string ?: v.string
                }
                RemoteModelOption(
                    providerID = providerID,
                    modelID = modelID,
                    name = name,
                    reasoning = item["reasoning"]?.bool ?: variants.isNotEmpty(),
                    variants = variants,
                )
            }
            return SessionSelection(
                runtime = runtime,
                currentAgent = currentAgent,
                currentProviderID = currentProviderID,
                currentModelID = currentModelID,
                agents = agents,
                models = models,
                currentModelName = currentModelName,
                currentVariant = currentVariant,
            )
        }
    }
}

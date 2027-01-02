package dev.miao.core

data class ToolCallDisplay(
    val name: String,
    val detail: String,
    val status: String?,
)

data class RenderedSessionMessage(
    val id: String,
    val type: String,
    val isUser: Boolean,
    val text: String,
    val attachments: List<String> = emptyList(),
    val reasoning: List<String> = emptyList(),
    val tools: List<ToolCallDisplay> = emptyList(),
    val errorText: String? = null,
    val modelLabel: String? = null,
    val isRunning: Boolean = false,
    val liveActivity: String? = null,
    val isMetaNotice: Boolean = false,
    val isTerminalScreen: Boolean = false,
    val generatedFiles: List<String> = emptyList(),
    val createdAtMs: Long? = null,
) {
    val isLiveOnly: Boolean
        get() = isRunning && text.isEmpty() && errorText == null && attachments.isEmpty()

    val searchableText: String
        get() = listOfNotNull(
            text.takeIf { it.isNotBlank() },
            attachments.takeIf { it.isNotEmpty() }?.joinToString(" "),
            errorText?.takeIf { it.isNotBlank() },
        ).joinToString("\n")
}

/**
 * Parses `SessionTimeline` message maps (`type` / `content` / `text` / `command` / `summary` / `error`)
 * into UI-ready items matching iOS `MessageView`, with fallback support for legacy `role` / `parts`.
 */
object SessionMessageDisplay {
    fun messageType(message: Map<String, JsonValue>): String =
        message["type"]?.string ?: message["role"]?.string ?: "assistant"

    fun parse(message: Map<String, JsonValue>): RenderedSessionMessage? {
        val id = message["id"]?.string.orEmpty()
        val type = messageType(message)
        return when (type) {
            "user" -> parseUser(id, message)
            "assistant" -> parseAssistant(id, message)
            "shell" -> parseShell(id, message)
            "compaction" -> parseCompaction(id, message)
            "agent-switched", "model-switched" -> parseSwitch(id, type, message)
            else -> parseFallback(id, type, message)
        }
    }

    private fun parseUser(id: String, message: Map<String, JsonValue>): RenderedSessionMessage? {
        val parts = message["content"]?.array ?: message["parts"]?.array ?: emptyList()
        val text = message["text"]?.string?.trim()?.takeIf { it.isNotEmpty() }
            ?: parts.mapNotNull { it["text"]?.string?.trim()?.takeIf { s -> s.isNotEmpty() } }
                .joinToString("\n\n")
        val attachments = extractAttachments(message)
        if (text.isEmpty() && attachments.isEmpty()) return null
        return RenderedSessionMessage(
            id = id,
            type = "user",
            isUser = true,
            text = text,
            attachments = attachments,
            createdAtMs = createdMs(message),
        )
    }

    private fun parseAssistant(id: String, message: Map<String, JsonValue>): RenderedSessionMessage? {
        val parts = message["content"]?.array ?: message["parts"]?.array ?: emptyList()
        val textParts = mutableListOf<String>()
        val reasoningParts = mutableListOf<String>()
        val toolParts = mutableListOf<ToolCallDisplay>()
        val generatedFiles = LinkedHashSet<String>()

        message["snapshot"]?.get("files")?.array?.forEach { entry ->
            entry.string?.trim()?.takeIf { it.isNotEmpty() }?.let { generatedFiles.add(it) }
        }

        message["text"]?.string?.trim()?.takeIf { it.isNotEmpty() }?.let { textParts.add(it) }
        message["summary"]?.string?.trim()?.takeIf { it.isNotEmpty() }?.let { textParts.add(it) }

        val modelRaw = formatModel(message["model"])
        val hasScreenPart = parts.any { it["id"]?.string == "screen" }
        val isTerminalScreen = id.startsWith("mtty_screen_") || hasScreenPart || modelRaw == "terminal"

        for (part in parts) {
            when (part["type"]?.string) {
                "text" -> {
                    val rawText = part["text"]?.string
                    val keepRaw = isTerminalScreen || part["id"]?.string == "screen"
                    val candidate = if (keepRaw) rawText?.takeIf { it.isNotBlank() } else rawText?.trim()?.takeIf { it.isNotEmpty() }
                    if (candidate != null) textParts.add(candidate)
                }
                "reasoning" -> part["text"]?.string?.trim()?.takeIf { it.isNotEmpty() }?.let { reasoningParts.add(it) }
                "tool", "tool-invocation" -> {
                    val name = part["name"]?.string ?: part["tool"]?.string ?: "tool"
                    val state = part["state"]
                    val status = state?.get("status")?.string ?: part["status"]?.string
                    val detail = extractToolDetail(part, state)
                    toolParts.add(ToolCallDisplay(name = name, detail = detail, status = status))
                    state?.get("outputPaths")?.array?.forEach { entry ->
                        entry.string?.trim()?.takeIf { it.isNotEmpty() }?.let { generatedFiles.add(it) }
                    }
                }
            }
        }

        val combinedText = if (isTerminalScreen) {
            textParts.joinToString("\n")
        } else {
            textParts.joinToString("\n\n").trim()
        }
        val attachments = extractAttachments(message)
        val errorText = extractError(message["error"])
        val running = message["time"]?.get("completed") == null ||
            toolParts.any { it.status == "pending" || it.status == "running" }

        val liveActivity = if (running) {
            computeLiveActivity(toolParts, reasoningParts, hasFinalContent = combinedText.isNotEmpty() || errorText != null, isTerminalScreen = isTerminalScreen)
        } else {
            null
        }

        val isLiveOnly = running && combinedText.isEmpty() && errorText == null && attachments.isEmpty()
        if (isLiveOnly) {
            if (liveActivity == null && toolParts.isEmpty() && reasoningParts.isEmpty()) return null
            if (liveActivity != null) {
                return RenderedSessionMessage(
                    id = id,
                    type = "assistant",
                    isUser = false,
                    text = "",
                    reasoning = reasoningParts,
                    tools = toolParts,
                    isRunning = true,
                    liveActivity = liveActivity,
                    createdAtMs = createdMs(message),
                )
            }
        }

        if (combinedText.isEmpty() && attachments.isEmpty() && errorText == null && reasoningParts.isEmpty() && toolParts.isEmpty()) {
            return null
        }

        val modelLabel = modelRaw?.takeIf { it.isNotBlank() && it != "antigravity" && it != "terminal" }
        return RenderedSessionMessage(
            id = id,
            type = "assistant",
            isUser = false,
            text = combinedText,
            attachments = attachments,
            reasoning = reasoningParts,
            tools = toolParts,
            errorText = errorText,
            modelLabel = modelLabel,
            isRunning = running,
            liveActivity = liveActivity,
            isTerminalScreen = isTerminalScreen,
            generatedFiles = generatedFiles.toList(),
            createdAtMs = createdMs(message),
        )
    }

    private fun parseShell(id: String, message: Map<String, JsonValue>): RenderedSessionMessage? {
        val command = message["command"]?.string?.trim().orEmpty()
        val output = message["output"]?.string?.trim().orEmpty()
        if (command.isEmpty() && output.isEmpty()) return null
        val body = buildString {
            append("```sh\n")
            if (command.isNotEmpty()) append("$ ").append(command)
            if (output.isNotEmpty()) {
                if (command.isNotEmpty()) append("\n")
                append(output)
            }
            append("\n```")
        }
        return RenderedSessionMessage(id = id, type = "shell", isUser = false, text = body, createdAtMs = createdMs(message))
    }

    private fun parseCompaction(id: String, message: Map<String, JsonValue>): RenderedSessionMessage? {
        val summary = message["summary"]?.string?.trim() ?: message["text"]?.string?.trim() ?: ""
        if (summary.isEmpty()) return null
        return RenderedSessionMessage(id = id, type = "compaction", isUser = false, text = summary, createdAtMs = createdMs(message))
    }

    private fun parseSwitch(id: String, type: String, message: Map<String, JsonValue>): RenderedSessionMessage? {
        val label = if (type == "agent-switched") {
            val agent = message["agent"]?.string?.trim().orEmpty()
            if (agent.isEmpty()) return null
            "已切换智能体 · $agent"
        } else {
            val model = formatModel(message["model"]).orEmpty()
            if (model.isEmpty()) return null
            "已切换模型 · $model"
        }
        return RenderedSessionMessage(id = id, type = type, isUser = false, text = label, isMetaNotice = true, createdAtMs = createdMs(message))
    }

    private fun parseFallback(id: String, type: String, message: Map<String, JsonValue>): RenderedSessionMessage? {
        val text = message["text"]?.string?.trim()
            ?: message["summary"]?.string?.trim()
            ?: ""
        if (text.isEmpty()) return null
        return RenderedSessionMessage(id = id, type = type, isUser = false, text = text, createdAtMs = createdMs(message))
    }

    private fun createdMs(message: Map<String, JsonValue>): Long? =
        message["time"]?.get("created")?.long?.takeIf { it > 0L }

    private fun extractAttachments(message: Map<String, JsonValue>): List<String> =
        (message["attachments"]?.array ?: emptyList()).mapNotNull { item ->
            item["name"]?.string?.takeIf { it.isNotBlank() }
                ?: item["path"]?.string?.takeIf { it.isNotBlank() }
                ?: item["mime"]?.string?.takeIf { it.isNotBlank() }
        }

    private fun extractToolDetail(part: JsonValue, state: JsonValue?): String {
        val err = extractError(state?.get("error"))
        if (!err.isNullOrBlank()) return err

        val directOutput = state?.get("output")?.string?.trim()?.takeIf { it.isNotEmpty() }
            ?: part["output"]?.string?.trim()?.takeIf { it.isNotEmpty() }
        if (directOutput != null) return directOutput

        val contentText = (state?.get("content")?.array ?: emptyList())
            .mapNotNull { it["text"]?.string?.trim()?.takeIf { s -> s.isNotEmpty() } }
            .joinToString("\n")
        if (contentText.isNotEmpty()) return contentText

        val result = state?.get("result")?.takeUnless { it == JsonValue.Null }
        if (result != null) return formatValue(result)

        val input = state?.get("input")?.takeUnless { it == JsonValue.Null }
        if (input != null) {
            val formatted = formatValue(input)
            if (formatted.isNotBlank() && formatted != "{}") return formatted
        }
        return ""
    }

    private fun computeLiveActivity(
        tools: List<ToolCallDisplay>,
        reasoning: List<String>,
        hasFinalContent: Boolean,
        isTerminalScreen: Boolean,
    ): String? {
        val activeTool = tools.lastOrNull { it.status == "pending" || it.status == "running" }
        if (activeTool != null) return describeTool(activeTool.name)

        val firstLine = reasoning.lastOrNull()
            ?.lineSequence()
            ?.map { it.trim() }
            ?.firstOrNull { it.isNotEmpty() }
        if (!firstLine.isNullOrEmpty()) {
            return if (firstLine.length > 64) firstLine.take(61) + "…" else firstLine
        }

        if (hasFinalContent || isTerminalScreen) return null
        return "正在思考…"
    }

    private fun describeTool(name: String): String {
        val lower = name.lowercase()
        return when {
            lower.contains("read") || lower.contains("grep") || lower.contains("glob") ||
                lower.contains("find") || lower.contains("search") -> "正在查找代码…"
            lower.contains("edit") || lower.contains("write") || lower.contains("patch") -> "正在修改文件…"
            lower.contains("bash") || lower.contains("command") || lower.contains("shell") ||
                lower.contains("exec") -> "正在执行命令…"
            name.isBlank() -> "正在处理中…"
            else -> "正在调用 $name…"
        }
    }

    private fun formatModel(value: JsonValue?): String? = when (value) {
        null, JsonValue.Null -> null
        is JsonValue.Str -> value.value.trim().takeIf { it.isNotEmpty() }
        is JsonValue.Obj -> {
            val id = value["modelID"]?.string ?: value["id"]?.string ?: value["name"]?.string
            val variant = value["variant"]?.string?.takeIf { it.isNotBlank() }
            when {
                id.isNullOrBlank() -> null
                variant != null -> "$id · $variant"
                else -> id
            }
        }
        else -> null
    }

    private fun extractError(value: JsonValue?): String? = when (value) {
        null, JsonValue.Null -> null
        is JsonValue.Str -> value.value.trim().takeIf { it.isNotEmpty() }
        is JsonValue.Obj -> {
            value["message"]?.string?.trim()?.takeIf { it.isNotEmpty() }
                ?: value["error"]?.string?.trim()?.takeIf { it.isNotEmpty() }
                ?: value["name"]?.string?.trim()?.takeIf { it.isNotEmpty() }
                ?: CanonicalJson.encode(value)
        }
        else -> formatValue(value).takeIf { it.isNotBlank() }
    }

    private fun formatValue(value: JsonValue): String = when (value) {
        is JsonValue.Str -> value.value.trim()
        is JsonValue.Number -> value.token
        is JsonValue.Bool -> value.value.toString()
        JsonValue.Null -> ""
        else -> CanonicalJson.encode(value)
    }
}

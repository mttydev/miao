package dev.miao.app

import dev.miao.core.JsonValue
import dev.miao.core.ProtocolIncompatibleException
import java.util.UUID

data class SessionSummary(
    val id: String,
    val title: String,
    val projectID: String,
    val archived: Boolean,
    val pinned: Boolean,
    val active: Boolean = false,
    val share: String? = null,
    val updatedMs: Long? = null,
    val createdMs: Long? = null,
) {
    val isTerminal: Boolean get() = projectID == "mtty"

    companion object {
        fun parse(value: JsonValue): SessionSummary {
            val projectID = value["projectID"]?.string ?: throw ProtocolIncompatibleException()
            val time = value["time"]
            return SessionSummary(
                id = value["id"]?.string ?: throw ProtocolIncompatibleException(),
                title = value["title"]?.string ?: throw ProtocolIncompatibleException(),
                projectID = projectID,
                archived = time?.get("archived") != null,
                pinned = time?.get("pinned") != null,
                active = value["active"]?.bool == true || projectID == "mtty",
                share = value["share"]?.get("url")?.string,
                updatedMs = time?.get("updated")?.long,
                createdMs = time?.get("created")?.long,
            )
        }
    }
}

data class BrowseEntry(
    val name: String,
    val path: String,
    val kind: String = "folder",
    val childCount: Int? = null,
)

data class ComposerAttachment(
    val id: UUID = UUID.randomUUID(),
    val name: String,
    val mimeType: String,
    val bytes: ByteArray,
    val isVideo: Boolean = false,
) {
    val sizeBytes: Long get() = bytes.size.toLong()
}

enum class OutboxStatus { SENDING, ACCEPTED, FAILED, UNCERTAIN }

data class OutboxPrompt(
    val id: UUID = UUID.randomUUID(),
    val text: String,
    val queued: Boolean = false,
    val immediate: Boolean = false,
    val attachments: List<ComposerAttachment> = emptyList(),
    val uploadedPaths: List<String> = emptyList(),
    val status: OutboxStatus = OutboxStatus.SENDING,
    val retryable: Boolean = false,
    val retryOnReconnect: Boolean = false,
    val detail: String? = null,
    val uploadPercent: Int? = null,
)

data class SlashSuggestion(
    val command: String,
    val description: String,
    val isInspection: Boolean = false,
)

data class QuestionOption(
    val label: String,
    val description: String = "",
)

data class QuestionItem(
    val header: String,
    val question: String,
    val options: List<QuestionOption>,
    val multiple: Boolean = false,
)

data class InteractiveQuestion(
    val requestID: String,
    val items: List<QuestionItem>,
) {
    companion object {
        fun parseRemote(value: JsonValue): InteractiveQuestion? {
            val id = value["id"]?.string ?: return null
            val rawQuestions = value["questions"]?.array
            if (rawQuestions != null && rawQuestions.isNotEmpty()) {
                val parsed = rawQuestions.mapNotNull { q ->
                    val question = q["question"]?.string ?: q["text"]?.string ?: return@mapNotNull null
                    val header = q["header"]?.string ?: ""
                    val multiple = q["multiple"]?.bool == true || q["multiSelect"]?.bool == true
                    val options = (q["options"]?.array ?: emptyList()).mapNotNull { opt ->
                        val label = opt["label"]?.string ?: opt.string ?: return@mapNotNull null
                        QuestionOption(label, opt["description"]?.string ?: "")
                    }
                    QuestionItem(header, question, options, multiple)
                }
                if (parsed.isNotEmpty()) return InteractiveQuestion(id, parsed)
            }
            val text = value["text"]?.string ?: value["question"]?.string ?: return null
            val options = (value["options"]?.array ?: emptyList()).mapNotNull { opt ->
                val label = opt["label"]?.string ?: opt.string ?: return@mapNotNull null
                QuestionOption(label, opt["description"]?.string ?: "")
            }
            val multiple = value["multiple"]?.bool == true || value["multiSelect"]?.bool == true
            return InteractiveQuestion(
                requestID = id,
                items = listOf(QuestionItem(value["header"]?.string ?: "", text, options, multiple)),
            )
        }
    }
}

data class InboxEntry(
    val sessionID: String,
    val title: String,
    val projectID: String,
    val actions: List<String>,
    val questions: List<String>,
) {
    val count: Int get() = actions.size + questions.size

    val summary: String
        get() = actions.firstOrNull() ?: questions.firstOrNull() ?: "等待你的处理"

    companion object {
        fun parse(value: JsonValue): InboxEntry = InboxEntry(
            sessionID = value["sessionID"]?.string ?: throw ProtocolIncompatibleException(),
            title = value["title"]?.string ?: throw ProtocolIncompatibleException(),
            projectID = value["projectID"]?.string ?: throw ProtocolIncompatibleException(),
            actions = (value["permissions"]?.array ?: emptyList()).mapNotNull { it["action"]?.string },
            questions = (value["questions"]?.array ?: emptyList()).mapNotNull { it["text"]?.string },
        )
    }
}

data class ProviderSummary(
    val id: String,
    val name: String,
    val connected: Boolean,
    val allowsKey: Boolean,
    val environment: List<String>,
) {
    val editable: Boolean get() = allowsKey

    companion object {
        fun parse(value: JsonValue): ProviderSummary {
            val methods = value["methods"]?.array ?: emptyList()
            return ProviderSummary(
                id = value["id"]?.string ?: throw ProtocolIncompatibleException(),
                name = value["name"]?.string ?: throw ProtocolIncompatibleException(),
                connected = value["connected"]?.bool ?: false,
                allowsKey = methods.any { it["type"]?.string == "key" },
                environment = methods.filter { it["type"]?.string == "env" }
                    .flatMap { it["names"]?.array?.mapNotNull { name -> name.string } ?: emptyList() },
            )
        }
    }
}

data class ModelChoice(val providerID: String, val modelID: String, val name: String) {
    val key: String get() = "$providerID/$modelID"

    companion object {
        fun parse(value: JsonValue): ModelChoice = ModelChoice(
            providerID = value["providerID"]?.string ?: throw ProtocolIncompatibleException(),
            modelID = value["id"]?.string ?: throw ProtocolIncompatibleException(),
            name = value["name"]?.string ?: throw ProtocolIncompatibleException(),
        )
    }
}

data class ProviderDirectory(
    val providers: List<ProviderSummary>,
    val models: List<ModelChoice>,
    val defaults: Map<String, String>,
) {
    fun modelsOf(providerID: String): List<ModelChoice> = models.filter { it.providerID == providerID }

    val selected: ModelChoice?
        get() = providers.firstNotNullOfOrNull { provider ->
            val modelID = defaults[provider.id] ?: return@firstNotNullOfOrNull null
            models.firstOrNull { it.providerID == provider.id && it.modelID == modelID }
        }

    companion object {
        fun parse(value: JsonValue): ProviderDirectory? {
            val providers = value["providers"]?.array ?: return null
            val models = value["models"]?.array ?: return null
            val parsed = providers.map { ProviderSummary.parse(it) }
            return ProviderDirectory(
                providers = parsed.sortedBy { it.name.lowercase() },
                models = models.map { ModelChoice.parse(it) },
                defaults = (value["default"]?.objectMap ?: emptyMap()).mapNotNull { (key, item) ->
                    item.string?.let { key to it }
                }.toMap(),
            )
        }
    }
}

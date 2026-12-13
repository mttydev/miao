package dev.miao.app.local

import android.content.Context
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import dev.miao.app.InteractiveQuestion
import dev.miao.app.R
import dev.miao.app.RemoteDownloadedFile
import dev.miao.app.guessMimeType
import dev.miao.core.CanonicalJson
import dev.miao.core.JsonParseException
import dev.miao.core.JsonValue
import dev.miao.core.McpClient
import dev.miao.core.McpException
import java.io.File
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale
import java.util.TimeZone
import java.util.UUID
import java.util.concurrent.TimeUnit
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import okhttp3.Call
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.RequestBody.Companion.toRequestBody

class LocalAgentException(val text: String) : Exception(text)

data class LocalApproval(val tool: String, val detail: String)

/**
 * On-device assistant: talks to API-Key or OAuth providers directly from the phone
 * and runs sandbox tools (including native PPTX/DOCX/XLSX/PDF generation).
 */
class LocalAgent(private val context: Context, private val scope: CoroutineScope) {
    var providers by mutableStateOf<List<LocalProvider>>(emptyList())
        private set
    var selectedID by mutableStateOf<String?>(null)
        private set
    var sessions by mutableStateOf<List<LocalSession>>(emptyList())
        private set
    var currentID by mutableStateOf<String?>(null)
        private set
    var draftGroupID by mutableStateOf<String?>(null)
        private set
    var busy by mutableStateOf(false)
        private set
    var error by mutableStateOf<String?>(null)
    var approval by mutableStateOf<LocalApproval?>(null)
    var pendingQuestion by mutableStateOf<InteractiveQuestion?>(null)
    var groups by mutableStateOf<List<LocalSessionGroup>>(emptyList())
    var catalogProviders by mutableStateOf<Map<String, List<LocalCatalogModel>>>(emptyMap())
        private set
    var catalogRefreshing by mutableStateOf(false)
        private set
    var autoAllowTools by mutableStateOf(true)
    var mcpURL by mutableStateOf<String?>(null)
        private set
    var mcpTools by mutableStateOf<List<McpClient.Tool>>(emptyList())
        private set
    var mcpError by mutableStateOf<String?>(null)
        private set

    val workspace: File = File(context.filesDir, "LocalAgent/workspace")
    private val configFile = File(context.filesDir, "LocalAgent/config.json")
    private val sessionsFile = File(context.filesDir, "LocalAgent/sessions.json")
    private val catalogFile = File(context.filesDir, "LocalAgent/model-catalog.json")
    private var catalogFetchedAt: Long = 0L
    private var questionWaiter: CompletableDeferred<String>? = null
    private var task: Job? = null
    private var decision: CompletableDeferred<Boolean>? = null
    private var call: Call? = null
    private var mcp: McpClient? = null
    private val writtenFilesInTurn = mutableListOf<String>()

    init {
        workspace.mkdirs()
        load()
        loadCachedCatalog()
    }

    val provider: LocalProvider
        get() = providers.firstOrNull { it.id == selectedID } ?: LocalProvider()

    val ready: Boolean get() = provider.ready

    val messages: List<LocalMessage>
        get() = sessions.firstOrNull { it.id == currentID }?.messages ?: emptyList()

    fun displayName(modelID: String, target: LocalProvider? = null): String {
        val trimmed = modelID.trim()
        if (trimmed.isEmpty()) return ""
        val p = target ?: provider
        p.modelNames[trimmed]?.takeIf { it.isNotBlank() }?.let { return it }
        val cid = LocalPresets.catalogProviderID(p)
        if (cid != null) {
            catalogProviders[cid]?.firstOrNull { it.id == trimmed }?.name?.takeIf { it.isNotBlank() }?.let { return it }
        }
        for (list in catalogProviders.values) {
            list.firstOrNull { it.id == trimmed }?.name?.takeIf { it.isNotBlank() }?.let { return it }
        }
        return LocalPresets.fallbackDisplayName(trimmed)
    }

    fun catalogModelIDs(target: LocalProvider): List<String> {
        val cid = LocalPresets.catalogProviderID(target) ?: return emptyList()
        return catalogProviders[cid]?.map { it.id } ?: emptyList()
    }

    fun mergedModelOptions(target: LocalProvider): List<String> {
        val seen = LinkedHashSet<String>()
        fun addAll(items: List<String>) {
            for (raw in items) {
                val id = raw.trim()
                if (id.isNotEmpty()) seen.add(id)
            }
        }
        if (target.model.isNotBlank()) seen.add(target.model.trim())
        addAll(target.availableModels)
        addAll(catalogModelIDs(target))
        LocalPresets.matching(target)?.let { addAll(it.models) }
        return seen.toList()
    }

    suspend fun refreshModelCatalog(force: Boolean = false) {
        if (catalogRefreshing) return
        val now = System.currentTimeMillis() / 1000L
        if (!force && catalogProviders.isNotEmpty() && now - catalogFetchedAt < 12L * 3600L) return
        catalogRefreshing = true
        try {
            val pids = LocalPresets.all.mapNotNull { it.catalogProviderID }.toSet()
            val fetched = LocalOAuthClient.fetchMttyModelCatalog(pids)
            if (!fetched.isNullOrEmpty()) {
                catalogProviders = fetched
                catalogFetchedAt = System.currentTimeMillis() / 1000L
                storeCatalogCache()
            }
        } finally {
            catalogRefreshing = false
        }
    }

    suspend fun refreshActiveOAuthModels() {
        val current = provider
        if (!current.isOAuth || current.apiKey.isBlank()) return
        runCatching {
            val fetched: Pair<List<String>, Map<String, String>> = when (current.authKind) {
                LocalProvider.AuthKind.GithubCopilotOAuth -> LocalOAuthClient.fetchCopilotModels(current.apiKey)
                LocalProvider.AuthKind.OpenaiOAuth -> {
                    var active = current
                    val nowSec = System.currentTimeMillis() / 1000L
                    if (active.oauthRefreshToken.isNotBlank() && active.oauthExpiresAt > 0L && nowSec + 120L >= active.oauthExpiresAt) {
                        val refreshed = LocalOAuthClient.refreshOpenAIToken(active.oauthRefreshToken, active.oauthAccountID)
                        active = active.copy(
                            apiKey = refreshed.accessToken,
                            oauthRefreshToken = refreshed.refreshToken.ifBlank { active.oauthRefreshToken },
                            oauthExpiresAt = refreshed.expiresAt,
                            oauthAccountID = refreshed.accountID.ifBlank { active.oauthAccountID },
                        )
                        save(active)
                    }
                    LocalOAuthClient.fetchOpenAICodexModels(active.apiKey, active.oauthAccountID)
                }
                LocalProvider.AuthKind.GoogleOAuth -> {
                    var active = current
                    val nowSec = System.currentTimeMillis() / 1000L
                    if (active.oauthRefreshToken.isNotBlank() && active.oauthExpiresAt > 0L && nowSec + 120L >= active.oauthExpiresAt) {
                        val refreshed = LocalOAuthClient.refreshGoogleToken(active.oauthRefreshToken)
                        active = active.copy(
                            apiKey = refreshed.accessToken,
                            oauthRefreshToken = refreshed.refreshToken.ifBlank { active.oauthRefreshToken },
                            oauthExpiresAt = refreshed.expiresAt,
                        )
                        save(active)
                    }
                    if (active.oauthProjectID.isBlank()) {
                        val projectID = LocalOAuthClient.fetchGoogleProjectID(active.apiKey)
                        active = active.copy(oauthProjectID = projectID)
                        save(active)
                    }
                    LocalOAuthClient.fetchGoogleAvailableModels(active.apiKey, active.oauthProjectID)
                }
                LocalProvider.AuthKind.CommandCodeOAuth -> LocalOAuthClient.fetchCommandCodeModels(current.apiKey)
                LocalProvider.AuthKind.ApiKey -> emptyList<String>() to emptyMap()
            }
            val (ids, names) = fetched
            if (ids.isNotEmpty() || names.isNotEmpty()) {
                val latest = providers.firstOrNull { it.id == current.id } ?: current
                val mergedNames = latest.modelNames + names
                val nextModel = latest.model.ifBlank { ids.firstOrNull().orEmpty() }
                save(
                    latest.copy(
                        model = nextModel,
                        availableModels = if (ids.isNotEmpty()) ids else latest.availableModels,
                        modelNames = mergedNames,
                    ),
                )
            }
        }
    }

    fun save(next: LocalProvider) {
        providers = if (providers.any { it.id == next.id }) {
            providers.map { if (it.id == next.id) next else it }
        } else {
            providers + next
        }
        if (selectedID == null) selectedID = next.id
        storeConfig()
    }

    fun select(id: String?) {
        selectedID = id
        storeConfig()
    }

    fun remove(id: String) {
        providers = providers.filterNot { it.id == id }
        if (selectedID == id) selectedID = providers.firstOrNull()?.id
        storeConfig()
    }

    fun setMcp(raw: String) {
        val trimmed = raw.trim()
        mcpURL = trimmed.ifEmpty { null }
        mcp = null
        mcpTools = emptyList()
        mcpError = null
        storeConfig()
        scope.launch { refreshMcp() }
    }

    suspend fun refreshMcp() {
        val raw = mcpURL ?: return
        mcpError = null
        try {
            val client = McpClient(raw)
            client.connect()
            mcpTools = client.tools()
            mcp = client
        } catch (failure: Throwable) {
            mcpTools = emptyList()
            mcp = null
            mcpError = if (failure is McpException) failure.text else context.getString(R.string.local_mcp_connect_failed)
        }
    }

    /** Starts an unsaved blank draft without polluting `sessions` or `sessions.json`. */
    fun newSession(groupID: String? = null) {
        stop()
        draftGroupID = groupID?.takeIf { id -> groups.any { it.id == id } }
        currentID = null
    }

    fun selectSession(id: String) {
        if (sessions.none { it.id == id }) return
        stop()
        draftGroupID = null
        currentID = id
    }

    fun renameSession(id: String, title: String) {
        sessions = sessions.map { if (it.id == id) it.copy(title = title.trim()) else it }
        persist()
    }

    fun deleteSession(id: String) {
        sessions = sessions.filterNot { it.id == id }
        if (currentID == id) {
            currentID = sessions.firstOrNull()?.id
            draftGroupID = null
        }
        persist()
    }

    fun clear() {
        stop()
        val id = currentID ?: return
        sessions = sessions.filterNot { it.id == id }
        currentID = null
        draftGroupID = null
        persist()
    }

    fun send(text: String, images: List<String> = emptyList()) {
        val prompt = text.trim()
        if ((prompt.isEmpty() && images.isEmpty()) || busy || !ready) return
        error = null
        val attached = images.take(LocalImages.MAX_IMAGES)
        val userMsg = LocalMessage(
            role = LocalMessage.Role.User,
            text = prompt.ifEmpty { context.getString(R.string.local_image_placeholder) },
            images = attached,
        )
        if (currentID == null || sessions.none { it.id == currentID }) {
            val fresh = LocalSession(
                title = userMsg.text.take(30),
                messages = listOf(userMsg),
                updated = System.currentTimeMillis(),
                groupID = draftGroupID,
            )
            sessions = listOf(fresh) + sessions
            currentID = fresh.id
            draftGroupID = null
        } else {
            updateMessages { it.add(userMsg) }
        }
        persist()
        startTurn()
    }

    fun retryLast() {
        if (busy || !ready) return
        val session = sessions.firstOrNull { it.id == currentID } ?: return
        val list = session.messages.toMutableList()
        while (list.isNotEmpty() && list.last().role != LocalMessage.Role.User) list.removeAt(list.size - 1)
        if (list.none { it.role == LocalMessage.Role.User }) return
        replaceMessages(list)
        persist()
        error = null
        startTurn()
    }

    fun rewind(before: String): String? {
        if (busy) return null
        val session = sessions.firstOrNull { it.id == currentID } ?: return null
        val position = session.messages.indexOfFirst { it.id == before }
        if (position < 0) return null
        val text = session.messages[position].text
        val next = session.messages.subList(0, position).toMutableList()
        if (next.isEmpty()) {
            sessions = sessions.filterNot { it.id == session.id }
            currentID = null
        } else {
            replaceMessages(next)
        }
        persist()
        return text
    }

    fun stop() {
        decision?.complete(false)
        decision = null
        approval = null
        questionWaiter?.complete("User cancelled.")
        questionWaiter = null
        pendingQuestion = null
        task?.cancel()
        task = null
        call?.cancel()
        call = null
        busy = false
    }

    fun resolve(approved: Boolean) {
        approval = null
        decision?.complete(approved)
        decision = null
    }

    private fun startTurn() {
        busy = true
        writtenFilesInTurn.clear()
        task = scope.launch {
            try {
                run()
            } finally {
                busy = false
            }
        }
    }

    private suspend fun run() {
        repeat(8) {
            if (!busy) return
            val reply = try {
                complete()
            } catch (failure: Throwable) {
                error = message(failure)
                return
            }
            if (reply.tools.isEmpty()) {
                val attachedFiles = writtenFilesInTurn.distinct()
                if (reply.streamed) {
                    if (attachedFiles.isNotEmpty()) {
                        updateMessages { list ->
                            if (list.isNotEmpty() && list.last().role == LocalMessage.Role.Assistant) {
                                list[list.lastIndex] = list.last().copy(files = attachedFiles)
                            }
                        }
                    }
                } else {
                    updateMessages {
                        it.add(
                            LocalMessage(
                                role = LocalMessage.Role.Assistant,
                                text = reply.text,
                                files = attachedFiles,
                            ),
                        )
                    }
                }
                writtenFilesInTurn.clear()
                persist()
                return
            }
            for (tool in reply.tools) {
                if (!busy) return
                perform(tool)
            }
        }
        val attachedFiles = writtenFilesInTurn.distinct()
        writtenFilesInTurn.clear()
        updateMessages {
            it.add(
                LocalMessage(
                    role = LocalMessage.Role.Assistant,
                    text = context.getString(R.string.local_tool_limit),
                    files = attachedFiles,
                ),
            )
        }
        persist()
    }

    private data class ToolCall(val id: String, val name: String, val arguments: String)
    private data class Reply(val text: String, val tools: List<ToolCall>, val streamed: Boolean)

    private suspend fun complete(): Reply {
        var active = provider
        val nowSec = System.currentTimeMillis() / 1000L
        if (active.authKind == LocalProvider.AuthKind.OpenaiOAuth) {
            if (active.oauthRefreshToken.isNotBlank() && active.oauthExpiresAt > 0L && nowSec + 120L >= active.oauthExpiresAt) {
                val refreshed = LocalOAuthClient.refreshOpenAIToken(active.oauthRefreshToken, active.oauthAccountID)
                active = active.copy(
                    apiKey = refreshed.accessToken,
                    oauthRefreshToken = refreshed.refreshToken.ifBlank { active.oauthRefreshToken },
                    oauthExpiresAt = refreshed.expiresAt,
                    oauthAccountID = refreshed.accountID.ifBlank { active.oauthAccountID },
                )
                save(active)
            }
            return completeOpenAIResponses(active)
        }
        if (active.authKind == LocalProvider.AuthKind.GoogleOAuth) {
            if (active.oauthRefreshToken.isNotBlank() && active.oauthExpiresAt > 0L && nowSec + 120L >= active.oauthExpiresAt) {
                val refreshed = LocalOAuthClient.refreshGoogleToken(active.oauthRefreshToken)
                active = active.copy(
                    apiKey = refreshed.accessToken,
                    oauthRefreshToken = refreshed.refreshToken.ifBlank { active.oauthRefreshToken },
                    oauthExpiresAt = refreshed.expiresAt,
                )
                save(active)
            }
            if (active.oauthProjectID.isBlank()) {
                val projectID = LocalOAuthClient.fetchGoogleProjectID(active.apiKey)
                active = active.copy(oauthProjectID = projectID)
                save(active)
            }
            return completeGoogleAccount(active)
        }

        return completeChatCompletions(active)
    }

    private suspend fun completeChatCompletions(current: LocalProvider): Reply = withContext(Dispatchers.IO) {
        val endpoint = endpoint(current)
        val body = CanonicalJson.encodeBytes(
            JsonValue.obj(
                "model" to JsonValue.of(current.model),
                "messages" to JsonValue.Arr(wireMessages()),
                "tools" to JsonValue.Arr(toolDefinitions()),
                "stream" to JsonValue.of(true),
            ),
        )
        val reqBuilder = Request.Builder()
            .url(endpoint)
            .post(body.toRequestBody("application/json".toMediaType()))
            .header("Authorization", "Bearer " + current.apiKey)
            .header("Content-Type", "application/json")
        if (current.authKind == LocalProvider.AuthKind.GithubCopilotOAuth) {
            reqBuilder.header("X-GitHub-Api-Version", "2026-06-01")
            reqBuilder.header("User-Agent", "miao/android")
            reqBuilder.header("Openai-Intent", "conversation-edits")
        } else if (current.authKind == LocalProvider.AuthKind.CommandCodeOAuth) {
            reqBuilder.header("x-command-code-version", LocalOAuthClient.COMMAND_CODE_CLI_VERSION)
        }
        val active = client.newCall(reqBuilder.build())
        call = active
        var text = ""
        val builders = linkedMapOf<Int, MutableToolBuilder>()
        var streamed = false
        try {
            active.execute().use { response ->
                if (!response.isSuccessful) {
                    val preview = response.body?.bytes()?.take(400)?.toByteArray()?.toString(Charsets.UTF_8) ?: ""
                    throw LocalAgentException(context.getString(R.string.local_error_provider_status, response.code, preview))
                }
                val source = response.body?.source() ?: throw LocalAgentException(context.getString(R.string.local_error_unparseable_response))
                while (!source.exhausted()) {
                    if (!busy) break
                    val line = source.readUtf8Line() ?: break
                    if (!line.startsWith("data:")) continue
                    val payload = line.substring(5).trim()
                    if (payload == "[DONE]") break
                    val value = try {
                        CanonicalJson.parse(payload)
                    } catch (_: JsonParseException) {
                        continue
                    }
                    val delta = value["choices"]?.array?.firstOrNull()?.get("delta") ?: continue
                    val piece = delta["content"]?.string
                    if (!piece.isNullOrEmpty()) {
                        text += piece
                        val snapshot = text
                        val alreadyStreamed = streamed
                        streamed = true
                        withContext(Dispatchers.Main.immediate) {
                            if (alreadyStreamed) {
                                updateMessages { list ->
                                    if (list.isNotEmpty() && list.last().role == LocalMessage.Role.Assistant) {
                                        list[list.lastIndex] = list.last().copy(text = snapshot)
                                    }
                                }
                            } else {
                                updateMessages { it.add(LocalMessage(role = LocalMessage.Role.Assistant, text = snapshot)) }
                            }
                        }
                    }
                    val deltaCalls = delta["tool_calls"]?.array ?: emptyList()
                    for (dc in deltaCalls) {
                        val idx = dc["index"]?.long?.toInt() ?: 0
                        val entry = builders.getOrPut(idx) { MutableToolBuilder() }
                        dc["id"]?.string?.takeIf { it.isNotEmpty() }?.let { entry.id = it }
                        val fn = dc["function"]
                        fn?.get("name")?.string?.takeIf { it.isNotEmpty() }?.let { n ->
                            if (entry.name.isEmpty()) entry.name = n else if (entry.name != n) entry.name += n
                        }
                        fn?.get("arguments")?.string?.let { entry.arguments.append(it) }
                    }
                }
            }
        } finally {
            call = null
        }

        val tools = builders.entries.sortedBy { it.key }.mapNotNull { (_, b) ->
            if (b.name.isBlank()) null
            else ToolCall(
                id = b.id ?: UUID.randomUUID().toString(),
                name = b.name,
                arguments = b.arguments.toString().trim().ifEmpty { "{}" },
            )
        }
        if (tools.isNotEmpty() && text.isEmpty() && streamed) {
            withContext(Dispatchers.Main.immediate) {
                updateMessages { if (it.isNotEmpty() && it.last().role == LocalMessage.Role.Assistant) it.removeAt(it.lastIndex) }
            }
            streamed = false
        }
        if (tools.isNotEmpty()) Reply(text, tools, streamed)
        else Reply(text.ifEmpty { context.getString(R.string.local_error_empty_reply) }, emptyList(), streamed)
    }

    private suspend fun completeOpenAIResponses(active: LocalProvider): Reply = withContext(Dispatchers.IO) {
        val base = active.baseURL.trim().trimEnd('/')
        val url = when {
            base.endsWith("/responses") -> base
            base.isEmpty() -> "https://chatgpt.com/backend-api/codex/responses"
            else -> "$base/responses"
        }
        val responsesTools = toolDefinitions().mapNotNull { item ->
            val fn = item["function"] ?: return@mapNotNull null
            val name = fn["name"]?.string ?: return@mapNotNull null
            JsonValue.obj(
                "type" to JsonValue.of("function"),
                "name" to JsonValue.of(name),
                "description" to JsonValue.of(fn["description"]?.string.orEmpty()),
                "parameters" to (fn["parameters"] ?: JsonValue.obj("type" to JsonValue.of("object"), "properties" to JsonValue.obj())),
            )
        }
        val inputItems = messages.map { msg ->
            when (msg.role) {
                LocalMessage.Role.User -> {
                    val content = mutableListOf<JsonValue>(
                        JsonValue.obj("type" to JsonValue.of("input_text"), "text" to JsonValue.of(msg.text)),
                    )
                    for (img in msg.images) {
                        content += JsonValue.obj("type" to JsonValue.of("input_image"), "image_url" to JsonValue.of("data:image/jpeg;base64,$img"))
                    }
                    JsonValue.obj("role" to JsonValue.of("user"), "content" to JsonValue.Arr(content))
                }
                LocalMessage.Role.Assistant -> JsonValue.obj(
                    "role" to JsonValue.of("assistant"),
                    "content" to JsonValue.Arr(listOf(JsonValue.obj("type" to JsonValue.of("output_text"), "text" to JsonValue.of(msg.text)))),
                )
                LocalMessage.Role.Tool -> JsonValue.obj(
                    "role" to JsonValue.of("user"),
                    "content" to JsonValue.Arr(listOf(JsonValue.obj("type" to JsonValue.of("input_text"), "text" to JsonValue.of("[${msg.toolName ?: "tool"}] ${msg.text}")))),
                )
            }
        }
        val payloadBytes = CanonicalJson.encodeBytes(
            JsonValue.obj(
                "model" to JsonValue.of(active.model),
                "instructions" to JsonValue.of(systemPromptText()),
                "input" to JsonValue.Arr(inputItems),
                "tools" to JsonValue.Arr(responsesTools),
                "store" to JsonValue.of(false),
                "stream" to JsonValue.of(true),
            ),
        )
        val reqBuilder = Request.Builder()
            .url(url)
            .post(payloadBytes.toRequestBody("application/json".toMediaType()))
            .header("Authorization", "Bearer ${active.apiKey}")
            .header("Content-Type", "application/json")
            .header("originator", "miao")
            .header("User-Agent", "miao/android")
        if (active.oauthAccountID.isNotBlank()) {
            reqBuilder.header("ChatGPT-Account-Id", active.oauthAccountID)
        }
        val activeCall = client.newCall(reqBuilder.build())
        call = activeCall
        var text = ""
        var streamed = false
        val callOrder = mutableListOf<String>()
        val callsByItemID = linkedMapOf<String, MutableToolBuilder>()
        try {
            activeCall.execute().use { response ->
                if (!response.isSuccessful) {
                    val preview = response.body?.bytes()?.take(400)?.toByteArray()?.toString(Charsets.UTF_8) ?: ""
                    throw LocalAgentException(context.getString(R.string.local_error_provider_status, response.code, preview))
                }
                val source = response.body?.source() ?: throw LocalAgentException(context.getString(R.string.local_error_unparseable_response))
                while (!source.exhausted()) {
                    if (!busy) break
                    val line = source.readUtf8Line() ?: break
                    if (!line.startsWith("data:")) continue
                    val payload = line.substring(5).trim()
                    if (payload == "[DONE]" || payload.isEmpty()) break
                    val event = runCatching { CanonicalJson.parse(payload) }.getOrNull() ?: continue
                    when (event["type"]?.string) {
                        "response.output_text.delta" -> {
                            val delta = event["delta"]?.string
                            if (!delta.isNullOrEmpty()) {
                                text += delta
                                val snapshot = text
                                val already = streamed
                                streamed = true
                                withContext(Dispatchers.Main.immediate) {
                                    if (already) {
                                        updateMessages { list ->
                                            if (list.isNotEmpty() && list.last().role == LocalMessage.Role.Assistant) {
                                                list[list.lastIndex] = list.last().copy(text = snapshot)
                                            }
                                        }
                                    } else {
                                        updateMessages { it.add(LocalMessage(role = LocalMessage.Role.Assistant, text = snapshot)) }
                                    }
                                }
                            }
                        }
                        "response.output_item.added", "response.output_item.done" -> {
                            val item = event["item"] ?: continue
                            if (item["type"]?.string == "function_call") {
                                val itemID = item["id"]?.string ?: item["call_id"]?.string ?: UUID.randomUUID().toString()
                                val entry = callsByItemID.getOrPut(itemID) {
                                    callOrder += itemID
                                    MutableToolBuilder()
                                }
                                entry.id = item["call_id"]?.string ?: itemID
                                item["name"]?.string?.takeIf { it.isNotEmpty() }?.let { entry.name = it }
                                item["arguments"]?.string?.takeIf { it.isNotEmpty() }?.let { args ->
                                    if (event["type"]?.string == "response.output_item.done" || entry.arguments.isEmpty()) {
                                        entry.arguments.setLength(0)
                                        entry.arguments.append(args)
                                    }
                                }
                            }
                        }
                        "response.function_call_arguments.delta" -> {
                            val itemID = event["item_id"]?.string ?: continue
                            val delta = event["delta"]?.string ?: continue
                            val entry = callsByItemID.getOrPut(itemID) {
                                callOrder += itemID
                                MutableToolBuilder(id = itemID)
                            }
                            entry.arguments.append(delta)
                        }
                    }
                }
            }
        } finally {
            call = null
        }

        val tools = callOrder.mapNotNull { id ->
            val b = callsByItemID[id] ?: return@mapNotNull null
            if (b.name.isBlank()) null
            else ToolCall(
                id = b.id ?: id,
                name = b.name,
                arguments = b.arguments.toString().trim().ifEmpty { "{}" },
            )
        }
        if (tools.isNotEmpty() && text.isEmpty() && streamed) {
            withContext(Dispatchers.Main.immediate) {
                updateMessages { if (it.isNotEmpty() && it.last().role == LocalMessage.Role.Assistant) it.removeAt(it.lastIndex) }
            }
            streamed = false
        }
        if (tools.isNotEmpty()) Reply(text, tools, streamed)
        else Reply(text.ifEmpty { context.getString(R.string.local_error_empty_reply) }, emptyList(), streamed)
    }

    private suspend fun completeGoogleAccount(active: LocalProvider): Reply = withContext(Dispatchers.IO) {
        val root = active.baseURL.trim().trimEnd('/').ifEmpty { LocalOAuthClient.GOOGLE_CLOUDCODE_BASE_URL }
        val url = "$root/v1internal:streamGenerateContent?alt=sse"
        val contents = messages.map { msg ->
            when (msg.role) {
                LocalMessage.Role.User -> {
                    val parts = mutableListOf<JsonValue>(JsonValue.obj("text" to JsonValue.of(msg.text)))
                    for (img in msg.images) {
                        parts += JsonValue.obj(
                            "inlineData" to JsonValue.obj(
                                "mimeType" to JsonValue.of("image/jpeg"),
                                "data" to JsonValue.of(img),
                            ),
                        )
                    }
                    JsonValue.obj("role" to JsonValue.of("user"), "parts" to JsonValue.Arr(parts))
                }
                LocalMessage.Role.Assistant -> JsonValue.obj(
                    "role" to JsonValue.of("model"),
                    "parts" to JsonValue.Arr(listOf(JsonValue.obj("text" to JsonValue.of(msg.text)))),
                )
                LocalMessage.Role.Tool -> JsonValue.obj(
                    "role" to JsonValue.of("user"),
                    "parts" to JsonValue.Arr(listOf(JsonValue.obj("text" to JsonValue.of("[${msg.toolName ?: "tool"}] ${msg.text}")))),
                )
            }
        }
        val decls = toolDefinitions().mapNotNull { item ->
            val fn = item["function"] ?: return@mapNotNull null
            val name = fn["name"]?.string ?: return@mapNotNull null
            val fields = linkedMapOf<String, JsonValue>("name" to JsonValue.of(name))
            fn["description"]?.string?.takeIf { it.isNotEmpty() }?.let { fields["description"] = JsonValue.of(it) }
            fn["parameters"]?.let { fields["parameters"] = sanitizeGeminiSchema(it) }
            JsonValue.Obj(fields)
        }
        val innerRequest = JsonValue.obj(
            "contents" to JsonValue.Arr(contents),
            "systemInstruction" to JsonValue.obj(
                "role" to JsonValue.of("user"),
                "parts" to JsonValue.Arr(listOf(JsonValue.obj("text" to JsonValue.of(systemPromptText())))),
            ),
            "tools" to JsonValue.Arr(listOf(JsonValue.obj("functionDeclarations" to JsonValue.Arr(decls)))),
            "generationConfig" to JsonValue.obj(
                "thinkingConfig" to JsonValue.obj("includeThoughts" to JsonValue.of(false)),
            ),
        )
        val envelope = JsonValue.obj(
            "project" to JsonValue.of(active.oauthProjectID),
            "model" to JsonValue.of(active.model),
            "request" to innerRequest,
            "requestType" to JsonValue.of("agent"),
            "userAgent" to JsonValue.of("antigravity"),
            "requestId" to JsonValue.of("agent-${UUID.randomUUID().toString().lowercase()}"),
        )
        val req = Request.Builder()
            .url(url)
            .post(CanonicalJson.encodeBytes(envelope).toRequestBody("application/json".toMediaType()))
            .header("Content-Type", "application/json")
            .header("Authorization", "Bearer ${active.apiKey}")
            .header("User-Agent", LocalOAuthClient.GOOGLE_USER_AGENT)
            .build()
        val activeCall = client.newCall(req)
        call = activeCall
        var text = ""
        var streamed = false
        val tools = mutableListOf<ToolCall>()
        try {
            activeCall.execute().use { response ->
                if (!response.isSuccessful) {
                    val preview = response.body?.bytes()?.take(400)?.toByteArray()?.toString(Charsets.UTF_8) ?: ""
                    throw LocalAgentException(context.getString(R.string.local_error_provider_status, response.code, preview))
                }
                val source = response.body?.source() ?: throw LocalAgentException(context.getString(R.string.local_error_unparseable_response))
                while (!source.exhausted()) {
                    if (!busy) break
                    val line = source.readUtf8Line() ?: break
                    if (!line.startsWith("data:")) continue
                    val payload = line.substring(5).trim()
                    if (payload.isEmpty() || payload == "[DONE]") continue
                    val raw = runCatching { CanonicalJson.parse(payload) }.getOrNull() ?: continue
                    val frame = raw["response"] ?: raw
                    val parts = frame["candidates"]?.array?.firstOrNull()?.get("content")?.get("parts")?.array ?: continue
                    for (part in parts) {
                        if (part["thought"]?.bool == true) continue
                        val piece = part["text"]?.string
                        if (!piece.isNullOrEmpty()) {
                            text += piece
                            val snapshot = text
                            val already = streamed
                            streamed = true
                            withContext(Dispatchers.Main.immediate) {
                                if (already) {
                                    updateMessages { list ->
                                        if (list.isNotEmpty() && list.last().role == LocalMessage.Role.Assistant) {
                                            list[list.lastIndex] = list.last().copy(text = snapshot)
                                        }
                                    }
                                } else {
                                    updateMessages { it.add(LocalMessage(role = LocalMessage.Role.Assistant, text = snapshot)) }
                                }
                            }
                        }
                        val fc = part["functionCall"]
                        val fnName = fc?.get("name")?.string
                        if (!fnName.isNullOrEmpty()) {
                            val argsObj = fc["args"] ?: JsonValue.obj()
                            val callID = fc["id"]?.string ?: UUID.randomUUID().toString()
                            tools += ToolCall(callID, fnName, CanonicalJson.encode(argsObj))
                        }
                    }
                }
            }
        } finally {
            call = null
        }

        if (tools.isNotEmpty() && text.isEmpty() && streamed) {
            withContext(Dispatchers.Main.immediate) {
                updateMessages { if (it.isNotEmpty() && it.last().role == LocalMessage.Role.Assistant) it.removeAt(it.lastIndex) }
            }
            streamed = false
        }
        if (tools.isNotEmpty()) Reply(text, tools, streamed)
        else Reply(text.ifEmpty { context.getString(R.string.local_error_empty_reply) }, emptyList(), streamed)
    }

    private fun sanitizeGeminiSchema(value: JsonValue): JsonValue {
        val obj = value as? JsonValue.Obj ?: return value
        val out = linkedMapOf<String, JsonValue>()
        obj["type"]?.string?.let { out["type"] = JsonValue.of(it.uppercase(Locale.ROOT)) }
        obj["description"]?.string?.let { out["description"] = JsonValue.of(it) }
        obj["enum"]?.let { out["enum"] = it }
        obj["required"]?.let { out["required"] = it }
        (obj["properties"] as? JsonValue.Obj)?.let { props ->
            out["properties"] = JsonValue.Obj(props.entries.mapValues { (_, v) -> sanitizeGeminiSchema(v) })
        }
        obj["items"]?.let { out["items"] = sanitizeGeminiSchema(it) }
        return JsonValue.Obj(out)
    }

    private class MutableToolBuilder(
        var id: String? = null,
        var name: String = "",
        val arguments: StringBuilder = StringBuilder(),
    )

    private fun endpoint(provider: LocalProvider): String {
        val trimmed = provider.baseURL.trim()
        if (trimmed.isEmpty()) throw LocalAgentException(context.getString(R.string.local_error_invalid_endpoint))
        val base = trimmed.trimEnd('/')
        return if (base.endsWith("/chat/completions")) base else "$base/chat/completions"
    }

    private fun systemPromptText(): String {
        val fmt = SimpleDateFormat("yyyy-MM-dd HH:mm (EEEE)", Locale.CHINA)
        val now = "${fmt.format(Date())} [${TimeZone.getDefault().id}]"
        return "You are miao running inside the user's phone. Current local time: $now. " +
            "You can search the internet with web_search for news and real-time information, fetch a specific webpage " +
            "with fetch_url, read/list/write text files in your workspace, generate real binary Office and PDF files " +
            "directly on the phone with create_pptx (.pptx PowerPoint slides), create_docx (.docx Word documents), " +
            "create_xlsx (.xlsx Excel spreadsheets), and create_pdf (.pdf documents), and call ask_question when you " +
            "want the user to pick among options or clarify requirements via an interactive popup card. Paths are relative " +
            "to the workspace (for example `slides.pptx`, `report.docx`, `budget.xlsx`, `summary.pdf`, or `hello.md`). " +
            "Whenever the user asks for a PPT / PowerPoint, Word, Excel, PDF, or any downloadable file, ALWAYS call " +
            "the corresponding creation tool directly (NEVER write Python scripts to generate Office files) so the app " +
            "immediately shows a native preview and download card below your reply. Be concise. When you create or change " +
            "a file, say which file you created or changed."
    }

    private fun wireMessages(): List<JsonValue> {
        val wire = mutableListOf<JsonValue>(
            JsonValue.obj("role" to JsonValue.of("system"), "content" to JsonValue.of(systemPromptText())),
        )
        for (message in messages) {
            when (message.role) {
                LocalMessage.Role.User -> {
                    if (message.images.isEmpty()) {
                        wire += JsonValue.obj("role" to JsonValue.of("user"), "content" to JsonValue.of(message.text))
                    } else {
                        val parts = mutableListOf<JsonValue>(
                            JsonValue.obj("type" to JsonValue.of("text"), "text" to JsonValue.of(message.text)),
                        )
                        for (image in message.images) {
                            parts += JsonValue.obj(
                                "type" to JsonValue.of("image_url"),
                                "image_url" to JsonValue.obj("url" to JsonValue.of("data:image/jpeg;base64,$image")),
                            )
                        }
                        wire += JsonValue.obj("role" to JsonValue.of("user"), "content" to JsonValue.Arr(parts))
                    }
                }
                LocalMessage.Role.Assistant ->
                    wire += JsonValue.obj("role" to JsonValue.of("assistant"), "content" to JsonValue.of(message.text))
                LocalMessage.Role.Tool ->
                    wire += JsonValue.obj(
                        "role" to JsonValue.of("user"),
                        "content" to JsonValue.of("[${message.toolName ?: "tool"}] ${message.text}"),
                    )
            }
        }
        return wire
    }

    private fun toolDefinitions(): List<JsonValue> = listOf(
        tool("web_search", "Search the web for up-to-date news, facts, and real-time information.", listOf("query")),
        tool("fetch_url", "Fetch an HTTP(S) URL and return its readable text content", listOf("url")),
        tool("list_files", "List files under a workspace directory", listOf("path")),
        tool("read_file", "Read a UTF-8 text file from the workspace", listOf("path")),
        tool("write_file", "Write a UTF-8 text file in the workspace", listOf("path", "content")),
        JsonValue.obj(
            "type" to JsonValue.of("function"),
            "function" to JsonValue.obj(
                "name" to JsonValue.of("create_pptx"),
                "description" to JsonValue.of("Create a real, natively editable 16:9 PowerPoint (.pptx) presentation file in the workspace."),
                "parameters" to JsonValue.obj(
                    "type" to JsonValue.of("object"),
                    "properties" to JsonValue.obj(
                        "path" to JsonValue.obj("type" to JsonValue.of("string"), "description" to JsonValue.of("Output filename ending in .pptx")),
                        "title" to JsonValue.obj("type" to JsonValue.of("string"), "description" to JsonValue.of("Presentation title")),
                        "theme" to JsonValue.obj("type" to JsonValue.of("string"), "description" to JsonValue.of("blue (default), dark, green, or warm")),
                        "slides" to JsonValue.obj(
                            "type" to JsonValue.of("array"),
                            "items" to JsonValue.obj(
                                "type" to JsonValue.of("object"),
                                "properties" to JsonValue.obj(
                                    "title" to JsonValue.obj("type" to JsonValue.of("string")),
                                    "subtitle" to JsonValue.obj("type" to JsonValue.of("string")),
                                    "bullets" to JsonValue.obj("type" to JsonValue.of("array"), "items" to JsonValue.obj("type" to JsonValue.of("string"))),
                                    "body" to JsonValue.obj("type" to JsonValue.of("string")),
                                    "table" to JsonValue.obj(
                                        "type" to JsonValue.of("array"),
                                        "items" to JsonValue.obj("type" to JsonValue.of("array"), "items" to JsonValue.obj("type" to JsonValue.of("string"))),
                                    ),
                                ),
                                "required" to JsonValue.Arr(listOf(JsonValue.of("title"))),
                            ),
                        ),
                    ),
                    "required" to JsonValue.Arr(listOf(JsonValue.of("path"), JsonValue.of("slides"))),
                ),
            ),
        ),
        JsonValue.obj(
            "type" to JsonValue.of("function"),
            "function" to JsonValue.obj(
                "name" to JsonValue.of("create_docx"),
                "description" to JsonValue.of("Create a real, natively editable Microsoft Word (.docx) document in the workspace."),
                "parameters" to JsonValue.obj(
                    "type" to JsonValue.of("object"),
                    "properties" to JsonValue.obj(
                        "path" to JsonValue.obj("type" to JsonValue.of("string")),
                        "title" to JsonValue.obj("type" to JsonValue.of("string")),
                        "content" to JsonValue.obj("type" to JsonValue.of("string"), "description" to JsonValue.of("Markdown content (# headings, - bullets, > quotes, | tables)")),
                        "blocks" to JsonValue.obj(
                            "type" to JsonValue.of("array"),
                            "items" to JsonValue.obj(
                                "type" to JsonValue.of("object"),
                                "properties" to JsonValue.obj(
                                    "type" to JsonValue.obj("type" to JsonValue.of("string")),
                                    "level" to JsonValue.obj("type" to JsonValue.of("integer")),
                                    "text" to JsonValue.obj("type" to JsonValue.of("string")),
                                    "items" to JsonValue.obj("type" to JsonValue.of("array"), "items" to JsonValue.obj("type" to JsonValue.of("string"))),
                                    "rows" to JsonValue.obj(
                                        "type" to JsonValue.of("array"),
                                        "items" to JsonValue.obj("type" to JsonValue.of("array"), "items" to JsonValue.obj("type" to JsonValue.of("string"))),
                                    ),
                                ),
                            ),
                        ),
                    ),
                    "required" to JsonValue.Arr(listOf(JsonValue.of("path"))),
                ),
            ),
        ),
        JsonValue.obj(
            "type" to JsonValue.of("function"),
            "function" to JsonValue.obj(
                "name" to JsonValue.of("create_xlsx"),
                "description" to JsonValue.of("Create a real, natively editable Microsoft Excel (.xlsx) workbook in the workspace."),
                "parameters" to JsonValue.obj(
                    "type" to JsonValue.of("object"),
                    "properties" to JsonValue.obj(
                        "path" to JsonValue.obj("type" to JsonValue.of("string")),
                        "sheets" to JsonValue.obj(
                            "type" to JsonValue.of("array"),
                            "items" to JsonValue.obj(
                                "type" to JsonValue.of("object"),
                                "properties" to JsonValue.obj(
                                    "name" to JsonValue.obj("type" to JsonValue.of("string")),
                                    "rows" to JsonValue.obj(
                                        "type" to JsonValue.of("array"),
                                        "items" to JsonValue.obj("type" to JsonValue.of("array"), "items" to JsonValue.obj("type" to JsonValue.of("string"))),
                                    ),
                                ),
                                "required" to JsonValue.Arr(listOf(JsonValue.of("name"), JsonValue.of("rows"))),
                            ),
                        ),
                        "rows" to JsonValue.obj(
                            "type" to JsonValue.of("array"),
                            "items" to JsonValue.obj("type" to JsonValue.of("array"), "items" to JsonValue.obj("type" to JsonValue.of("string"))),
                        ),
                    ),
                    "required" to JsonValue.Arr(listOf(JsonValue.of("path"))),
                ),
            ),
        ),
        JsonValue.obj(
            "type" to JsonValue.of("function"),
            "function" to JsonValue.obj(
                "name" to JsonValue.of("create_pdf"),
                "description" to JsonValue.of("Create a clean paginated A4 PDF (.pdf) file in the workspace."),
                "parameters" to JsonValue.obj(
                    "type" to JsonValue.of("object"),
                    "properties" to JsonValue.obj(
                        "path" to JsonValue.obj("type" to JsonValue.of("string")),
                        "title" to JsonValue.obj("type" to JsonValue.of("string")),
                        "content" to JsonValue.obj("type" to JsonValue.of("string")),
                    ),
                    "required" to JsonValue.Arr(listOf(JsonValue.of("path"), JsonValue.of("content"))),
                ),
            ),
        ),
        tool("ask_question", "Ask the user a structured single- or multi-select question.", listOf("question")),
    ) + mcpTools.map { definition ->
        JsonValue.obj(
            "type" to JsonValue.of("function"),
            "function" to JsonValue.obj(
                "name" to JsonValue.of(definition.name),
                "description" to JsonValue.of(definition.description),
                "parameters" to definition.inputSchema,
            ),
        )
    }

    private fun tool(name: String, description: String, parameters: List<String>): JsonValue = JsonValue.obj(
        "type" to JsonValue.of("function"),
        "function" to JsonValue.obj(
            "name" to JsonValue.of(name),
            "description" to JsonValue.of(description),
            "parameters" to JsonValue.obj(
                "type" to JsonValue.of("object"),
                "properties" to JsonValue.obj(*parameters.map { it to JsonValue.obj("type" to JsonValue.of("string")) }.toTypedArray()),
                "required" to JsonValue.Arr(parameters.map { JsonValue.of(it) }),
            ),
        ),
    )

    private suspend fun allowed(call: ToolCall): Boolean {
        if (autoAllowTools) return true
        if (call.name == "list_files" || call.name == "read_file" || call.name == "ask_question") return true
        val deferred = CompletableDeferred<Boolean>()
        decision = deferred
        approval = LocalApproval(call.name, call.arguments)
        return deferred.await()
    }

    private suspend fun perform(call: ToolCall) {
        updateMessages { it.add(LocalMessage(role = LocalMessage.Role.Tool, text = context.getString(R.string.local_tool_calling, call.name), toolName = call.name)) }
        persist()
        val arguments = try {
            CanonicalJson.parse(call.arguments).objectMap ?: emptyMap()
        } catch (_: JsonParseException) {
            emptyMap()
        }
        val result = try {
            if (!allowed(call)) {
                context.getString(R.string.local_tool_denied)
            } else if (mcpTools.any { it.name == call.name }) {
                callMcp(call)
            } else {
                when (call.name) {
                    "list_files" -> list(arguments["path"]?.string ?: ".")
                    "read_file" -> read(arguments["path"]?.string ?: "")
                    "write_file" -> write(arguments["path"]?.string ?: "", arguments["content"]?.string ?: "")
                    "create_pptx" -> createPptx(arguments)
                    "create_docx" -> createDocx(arguments)
                    "create_xlsx" -> createXlsx(arguments)
                    "create_pdf" -> createPdf(arguments)
                    "web_search" -> webSearch(arguments["query"]?.string ?: "")
                    "ask_question" -> askUserQuestion(JsonValue.Obj(arguments))
                    "fetch_url" -> fetch(arguments["url"]?.string ?: "")
                    else -> context.getString(R.string.local_tool_unknown, call.name)
                }
            }
        } catch (failure: Throwable) {
            context.getString(R.string.local_tool_failed, message(failure))
        }
        updateMessages { it.add(LocalMessage(role = LocalMessage.Role.Tool, text = result, toolName = call.name)) }
        persist()
    }

    private fun resolve(path: String): File {
        val clean = path.trim().removePrefix("./")
        val candidate = if (clean.isEmpty() || clean == ".") workspace else File(workspace, clean)
        val base = workspace.canonicalPath
        val target = candidate.canonicalPath
        if (target != base && !target.startsWith(base + File.separator)) {
            throw LocalAgentException(context.getString(R.string.local_error_path_outside))
        }
        return File(target)
    }

    private fun relativePathOf(file: File): String {
        val base = workspace.canonicalPath
        val target = file.canonicalPath
        return target.removePrefix(base).trimStart(File.separatorChar, '/').replace('\\', '/')
    }

    private fun writeBinaryFile(rawPath: String, requiredExt: String, bytes: ByteArray): Pair<File, String> {
        val cleaned = rawPath.trim().ifEmpty { "output.$requiredExt" }
        val finalPath = if (cleaned.lowercase(Locale.ROOT).endsWith(".$requiredExt")) cleaned else "$cleaned.$requiredExt"
        val file = resolve(finalPath)
        file.parentFile?.mkdirs()
        writeAtomic(file, bytes)
        val rel = relativePathOf(file)
        if (rel.isNotEmpty() && rel !in writtenFilesInTurn) writtenFilesInTurn += rel
        return file to rel
    }

    private fun createPptx(args: Map<String, JsonValue>): String {
        val rawPath = args["path"]?.string ?: "presentation.pptx"
        val title = args["title"]?.string ?: "Presentation"
        val theme = args["theme"]?.string ?: "blue"
        val slides = (args["slides"]?.array ?: emptyList()).mapNotNull { item ->
            val heading = item["title"]?.string?.takeIf { it.isNotBlank() } ?: return@mapNotNull null
            val subtitle = item["subtitle"]?.string
            val bullets = (item["bullets"]?.array ?: emptyList()).mapNotNull { it.string }
            val body = item["body"]?.string
            val table = (item["table"]?.array ?: emptyList()).map { row ->
                (row.array ?: emptyList()).map { cell -> cell.string ?: CanonicalJson.encode(cell) }
            }
            LocalDocumentBuilder.SlideSpec(heading, subtitle, bullets, body, table)
        }
        val bytes = LocalDocumentBuilder.buildPptx(title, theme, slides)
        val (file, rel) = writeBinaryFile(rawPath, "pptx", bytes)
        return "已生成 $rel（${file.length()} 字节，共 ${slides.size.coerceAtLeast(1)} 页）"
    }

    private fun createDocx(args: Map<String, JsonValue>): String {
        val rawPath = args["path"]?.string ?: "document.docx"
        val title = args["title"]?.string
        val blocks = (args["blocks"]?.array ?: emptyList()).mapNotNull { item ->
            when (item["type"]?.string?.lowercase(Locale.ROOT)) {
                "heading" -> LocalDocumentBuilder.DocBlock.Heading(item["level"]?.long?.toInt() ?: 1, item["text"]?.string.orEmpty())
                "paragraph" -> LocalDocumentBuilder.DocBlock.Paragraph(item["text"]?.string.orEmpty())
                "bullets" -> LocalDocumentBuilder.DocBlock.Bullets((item["items"]?.array ?: emptyList()).mapNotNull { it.string })
                "quote" -> LocalDocumentBuilder.DocBlock.Quote(item["text"]?.string.orEmpty())
                "table" -> LocalDocumentBuilder.DocBlock.Table(
                    (item["rows"]?.array ?: emptyList()).map { row ->
                        (row.array ?: emptyList()).map { it.string ?: CanonicalJson.encode(it) }
                    },
                )
                else -> null
            }
        }.ifEmpty {
            LocalDocumentBuilder.parseMarkdownBlocks(args["content"]?.string.orEmpty())
        }
        val bytes = LocalDocumentBuilder.buildDocx(title, blocks)
        val (file, rel) = writeBinaryFile(rawPath, "docx", bytes)
        return "已生成 $rel（${file.length()} 字节）"
    }

    private fun createXlsx(args: Map<String, JsonValue>): String {
        val rawPath = args["path"]?.string ?: "spreadsheet.xlsx"
        val sheets = (args["sheets"]?.array ?: emptyList()).mapNotNull { item ->
            val name = item["name"]?.string ?: "Sheet"
            val rows = (item["rows"]?.array ?: emptyList()).map { row ->
                (row.array ?: emptyList()).map { it.string ?: CanonicalJson.encode(it) }
            }
            LocalDocumentBuilder.SheetSpec(name, rows)
        }.ifEmpty {
            val rows = (args["rows"]?.array ?: emptyList()).map { row ->
                (row.array ?: emptyList()).map { it.string ?: CanonicalJson.encode(it) }
            }
            listOf(LocalDocumentBuilder.SheetSpec("Sheet1", rows))
        }
        val bytes = LocalDocumentBuilder.buildXlsx(sheets)
        val (file, rel) = writeBinaryFile(rawPath, "xlsx", bytes)
        return "已生成 $rel（${file.length()} 字节，共 ${sheets.size} 个工作表）"
    }

    private fun createPdf(args: Map<String, JsonValue>): String {
        val rawPath = args["path"]?.string ?: "document.pdf"
        val title = args["title"]?.string
        val content = args["content"]?.string.orEmpty()
        val bytes = LocalDocumentBuilder.buildPdf(title, content)
        val (file, rel) = writeBinaryFile(rawPath, "pdf", bytes)
        return "已生成 $rel（${file.length()} 字节）"
    }

    fun localDownloadedFile(relativePath: String): RemoteDownloadedFile? {
        val file = runCatching { resolve(relativePath) }.getOrNull() ?: return null
        if (!file.isFile) return null
        return RemoteDownloadedFile(
            remotePath = file.absolutePath,
            localFile = file,
            name = file.name,
            size = file.length().coerceAtLeast(0L),
            mimeType = guessMimeType(file.name),
        )
    }

    fun generatedFiles(message: LocalMessage): List<RemoteDownloadedFile> {
        if (message.role != LocalMessage.Role.Assistant) return emptyList()
        var candidatePaths = message.files
        if (candidatePaths.isEmpty()) {
            val all = messages
            val msgIndex = all.indexOfFirst { it.id == message.id }
            if (msgIndex > 0) {
                val legacy = mutableListOf<String>()
                var idx = msgIndex - 1
                while (idx >= 0) {
                    val prev = all[idx]
                    if (prev.role == LocalMessage.Role.User) break
                    if (prev.role == LocalMessage.Role.Tool &&
                        prev.toolName in setOf("write_file", "create_pptx", "create_docx", "create_xlsx", "create_pdf")
                    ) {
                        for (prefix in listOf("已写入 ", "已生成 ")) {
                            if (prev.text.startsWith(prefix)) {
                                val end = prev.text.indexOf('（').takeIf { it > prefix.length } ?: prev.text.indexOf('(')
                                if (end > prefix.length) {
                                    val name = prev.text.substring(prefix.length, end).trim()
                                    if (name.isNotEmpty() && name !in legacy) legacy.add(0, name)
                                }
                            }
                        }
                    }
                    idx -= 1
                }
                candidatePaths = legacy
            }
        }
        val seen = LinkedHashSet<String>()
        return candidatePaths.mapNotNull { rel ->
            val f = localDownloadedFile(rel) ?: return@mapNotNull null
            if (!seen.add(f.localFile.absolutePath)) null else f
        }
    }

    private fun list(path: String): String {
        val entries = resolve(path).list()?.sorted() ?: emptyList()
        return entries.ifEmpty { listOf(context.getString(R.string.local_list_empty)) }.joinToString("\n")
    }

    private fun read(path: String): String {
        val file = resolve(path)
        if (!file.isFile) throw LocalAgentException(context.getString(R.string.local_error_file_missing))
        val bytes = file.inputStream().use { it.readNBytes(200_000) }
        val text = String(bytes, Charsets.UTF_8)
        return text.ifEmpty { context.getString(R.string.local_file_empty) }
    }

    private fun write(path: String, content: String): String {
        val file = resolve(path)
        file.parentFile?.mkdirs()
        writeAtomic(file, content.toByteArray(Charsets.UTF_8))
        val rel = relativePathOf(file)
        if (rel.isNotEmpty() && rel !in writtenFilesInTurn) writtenFilesInTurn += rel
        return "已写入 $rel（${content.toByteArray(Charsets.UTF_8).size} 字节）"
    }

    private suspend fun callMcp(call: ToolCall): String {
        val client = mcp ?: return context.getString(R.string.local_error_mcp_not_connected)
        val arguments = try {
            CanonicalJson.parse(call.arguments)
        } catch (_: JsonParseException) {
            JsonValue.obj()
        }
        val result = client.callTool(call.name, arguments)
        return if (result.isError) context.getString(R.string.local_tool_failed, result.content) else result.content
    }

    private fun fetch(value: String): String = java.net.URI(value).let { uri ->
        val scheme = uri.scheme?.lowercase()
        if (scheme != "https" && scheme != "http") throw LocalAgentException(context.getString(R.string.local_error_invalid_endpoint))
        val request = Request.Builder().url(value).get().build()
        val active = client.newCall(request)
        call = active
        try {
            active.execute().use { response ->
                val bytes = response.body?.bytes()?.take(20_000)?.toByteArray() ?: ByteArray(0)
                "HTTP ${response.code}\n${String(bytes, Charsets.UTF_8)}"
            }
        } finally {
            call = null
        }
    }

    private fun message(failure: Throwable): String = when (failure) {
        is LocalAgentException -> failure.text
        is LocalOAuthException -> failure.text
        else -> failure.message ?: context.getString(R.string.local_error_unavailable)
    }

    private fun updateMessages(transform: (MutableList<LocalMessage>) -> Unit) {
        val session = sessions.firstOrNull { it.id == currentID } ?: return
        val list = session.messages.toMutableList()
        transform(list)
        replaceMessages(list)
    }

    private fun replaceMessages(list: MutableList<LocalMessage>) {
        sessions = sessions.map { session ->
            if (session.id != currentID) return@map session
            val title = session.title.ifEmpty {
                list.firstOrNull { it.role == LocalMessage.Role.User }?.text?.take(30) ?: ""
            }
            session.copy(messages = list.toList(), title = title, updated = System.currentTimeMillis())
        }
    }

    private fun loadGroups() {
        val file = File(context.filesDir, "LocalAgent/groups.json")
        if (!file.isFile) return
        runCatching {
            groups = (CanonicalJson.parse(file.readBytes()).array ?: emptyList()).mapNotNull { LocalSessionGroup.fromJson(it) }
        }
    }

    private fun loadCachedCatalog() {
        val parsed = readJson(catalogFile) ?: return
        catalogFetchedAt = parsed["fetchedAt"]?.long ?: 0L
        val providersObj = parsed["providers"] as? JsonValue.Obj ?: return
        val restored = linkedMapOf<String, List<LocalCatalogModel>>()
        for ((pid, arr) in providersObj.entries) {
            val models = (arr.array ?: emptyList()).mapNotNull { LocalCatalogModel.fromJson(it) }
            if (models.isNotEmpty()) restored[pid] = models
        }
        catalogProviders = restored
    }

    private fun storeCatalogCache() {
        val bytes = CanonicalJson.encodeBytes(
            JsonValue.obj(
                "fetchedAt" to JsonValue.of(catalogFetchedAt),
                "providers" to JsonValue.Obj(
                    catalogProviders.mapValues { (_, list) -> JsonValue.Arr(list.map { it.toJson() }) },
                ),
            ),
        )
        runCatching { writeAtomic(catalogFile, bytes) }
    }

    private fun load() {
        loadGroups()
        val config = readJson(configFile)
        if (config != null) {
            providers = (config["providers"]?.array ?: emptyList()).map { LocalProvider.fromJson(it) }
            selectedID = config["selected"]?.string
            mcpURL = config["mcp"]?.string
        }
        if (selectedID == null) selectedID = providers.firstOrNull()?.id
        val history = readJson(sessionsFile)
        if (history != null) {
            val loaded = (history.array ?: emptyList()).mapNotNull { LocalSession.fromJson(it) }
            val validGroupIDs = groups.map { it.id }.toSet()
            val cleaned = loaded
                .filter { it.messages.isNotEmpty() }
                .map { s -> if (s.groupID != null && s.groupID !in validGroupIDs) s.copy(groupID = null) else s }
            sessions = cleaned
            if (cleaned.size != loaded.size) persist()
        }
        // Start on a clean unsaved draft without inserting empty sessions.
        currentID = null
        if (mcpURL != null) scope.launch { refreshMcp() }
    }

    private fun readJson(file: File): JsonValue? {
        if (!file.isFile) return null
        return try {
            CanonicalJson.parse(file.readBytes())
        } catch (_: Exception) {
            null
        }
    }

    private fun storeConfig() {
        val bytes = CanonicalJson.encodeBytes(
            JsonValue.obj(
                "providers" to JsonValue.Arr(providers.map { it.toJson() }),
                "selected" to (selectedID?.let { JsonValue.of(it) } ?: JsonValue.Null),
                "mcp" to (mcpURL?.let { JsonValue.of(it) } ?: JsonValue.Null),
            ),
        )
        writeAtomic(configFile, bytes)
    }

    private fun persist() {
        val nonEmpty = sessions.filter { it.messages.isNotEmpty() }
        writeAtomic(sessionsFile, LocalSession.listJson(nonEmpty))
    }

    private fun writeAtomic(file: File, bytes: ByteArray) {
        file.parentFile?.mkdirs()
        val temporary = File(file.parentFile, ".${file.name}-" + UUID.randomUUID())
        temporary.writeBytes(bytes)
        if (!temporary.renameTo(file)) {
            file.delete()
            if (!temporary.renameTo(file)) throw LocalAgentException(context.getString(R.string.local_error_save_failed))
        }
    }

    companion object {
        private val client: OkHttpClient by lazy {
            OkHttpClient.Builder()
                .connectTimeout(30, TimeUnit.SECONDS)
                .readTimeout(120, TimeUnit.SECONDS)
                .writeTimeout(30, TimeUnit.SECONDS)
                .build()
        }
    }

    fun createGroup(name: String): LocalSessionGroup? {
        val clean = name.trim()
        if (clean.isEmpty()) return null
        val group = LocalSessionGroup(name = clean)
        groups = groups + group
        saveGroups()
        return group
    }

    fun renameGroup(id: String, name: String) {
        val clean = name.trim()
        if (clean.isEmpty()) return
        groups = groups.map { if (it.id == id) it.copy(name = clean) else it }
        saveGroups()
    }

    fun deleteGroup(id: String) {
        groups = groups.filterNot { it.id == id }
        if (draftGroupID == id) draftGroupID = null
        sessions = sessions.map { if (it.groupID == id) it.copy(groupID = null) else it }
        saveGroups()
        persist()
    }

    fun moveSession(sessionID: String, groupID: String?) {
        sessions = sessions.map { if (it.id == sessionID) it.copy(groupID = groupID) else it }
        persist()
    }

    private fun saveGroups() {
        runCatching {
            val file = File(context.filesDir, "LocalAgent/groups.json")
            file.parentFile?.mkdirs()
            val tmp = File(file.parentFile, ".groups.json.tmp")
            tmp.writeBytes(CanonicalJson.encodeBytes(JsonValue.Arr(groups.map { it.toJson() })))
            if (!tmp.renameTo(file)) {
                file.delete()
                tmp.renameTo(file)
            }
        }
    }

    fun resolveQuestion(answers: List<List<String>>, rejected: Boolean) {
        val waiter = questionWaiter ?: return
        questionWaiter = null
        pendingQuestion = null
        if (rejected) {
            waiter.complete("User dismissed the question.")
        } else {
            val formatted = answers.mapIndexed { idx, chosen ->
                "Q${idx + 1}: ${chosen.joinToString(", ")}"
            }.joinToString("\n")
            waiter.complete(formatted.ifEmpty { "No selection" })
        }
    }

    private suspend fun askUserQuestion(args: JsonValue): String {
        val parsed = InteractiveQuestion.parseRemote(
            JsonValue.obj(
                "id" to JsonValue.of(UUID.randomUUID().toString()),
                "questions" to (args["questions"] ?: JsonValue.Arr(
                    listOf(
                        JsonValue.obj(
                            "header" to (args["header"] ?: JsonValue.of("")),
                            "question" to (args["question"] ?: JsonValue.of("请选择")),
                            "options" to (args["options"] ?: JsonValue.Arr(emptyList())),
                            "multiple" to (args["multiple"] ?: JsonValue.of(false)),
                        ),
                    ),
                )),
            ),
        ) ?: return "Invalid question arguments"
        val deferred = CompletableDeferred<String>()
        questionWaiter = deferred
        pendingQuestion = parsed
        return deferred.await()
    }

    private suspend fun webSearch(rawQuery: String): String = withContext(Dispatchers.IO) {
        val query = rawQuery.trim()
        if (query.isEmpty()) return@withContext "Empty search query"
        val encoded = java.net.URLEncoder.encode(query, "UTF-8")
        val url = "https://cn.bing.com/search?q=$encoded&setlang=zh-hans"
        val request = Request.Builder()
            .url(url)
            .header("User-Agent", "Mozilla/5.0 (Linux; Android 15) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0 Mobile Safari/537.36")
            .header("Accept-Language", "zh-CN,zh;q=0.9,en;q=0.8")
            .build()
        val html = client.newCall(request).execute().use { resp ->
            if (!resp.isSuccessful) throw LocalAgentException("Search HTTP ${resp.code}")
            resp.body?.string().orEmpty()
        }
        val items = Regex("<li class=\"b_algo\"[\\s\\S]*?</li>")
            .findAll(html)
            .take(6)
            .mapNotNull { match ->
                val block = match.value
                val link = Regex("<a[^>]+href=\"(https?://[^\"]+)\"[^>]*>([\\s\\S]*?)</a>").find(block) ?: return@mapNotNull null
                val href = link.groupValues[1]
                val title = stripHtml(link.groupValues[2])
                val snippet = Regex("<p[^>]*>([\\s\\S]*?)</p>").find(block)?.groupValues?.get(1)?.let(::stripHtml).orEmpty()
                if (title.isEmpty()) null else "- $title\n  $href\n  $snippet"
            }
            .toList()
        if (items.isEmpty()) "No search results found for: $query" else items.joinToString("\n\n")
    }

    private fun stripHtml(raw: String): String = raw
        .replace(Regex("<[^>]+>"), " ")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&nbsp;", " ")
        .replace(Regex("\\s+"), " ")
        .trim()
}

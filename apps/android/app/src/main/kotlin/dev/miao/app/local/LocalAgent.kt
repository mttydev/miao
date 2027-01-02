package dev.miao.app.local

import android.content.Context
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import dev.miao.app.InteractiveQuestion
import dev.miao.app.KeystoreBox
import dev.miao.app.R
import dev.miao.app.RemoteDownloadedFile
import dev.miao.app.TaskNotifier
import dev.miao.app.guessMimeType
import dev.miao.core.CanonicalJson
import dev.miao.core.HubChatGroupSync
import dev.miao.core.HubChatSessionSync
import dev.miao.core.HubChatSyncResult
import dev.miao.core.JsonParseException
import dev.miao.core.JsonValue
import dev.miao.core.McpClient
import dev.miao.core.McpException
import dev.miao.core.MiaoWalletSnapshot
import dev.miao.core.ProviderBalance
import dev.miao.core.ProviderBalanceException
import dev.miao.core.ProviderBalanceKind
import dev.miao.core.ProviderBalanceSnapshot
import java.io.ByteArrayOutputStream
import java.io.EOFException
import java.io.File
import java.io.IOException
import java.net.ConnectException
import java.net.SocketTimeoutException
import java.net.URI
import java.net.UnknownHostException
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale
import java.util.TimeZone
import java.util.UUID
import java.util.concurrent.TimeUnit
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import okhttp3.Call
import okhttp3.ConnectionPool
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.RequestBody.Companion.toRequestBody

class LocalAgentException(
    val text: String,
    val retryable: Boolean = false,
    val statusCode: Int? = null,
) : Exception(text)

data class LocalApproval(val tool: String, val detail: String)

/**
 * On-device assistant: talks to API-Key or OAuth providers directly from the phone
 * and runs sandbox tools (including native PPTX/DOCX/XLSX/PDF generation).
 *
 * Each session runs independently in the background so switching chats or starting
 * a new draft never cancels or truncates an active reply, and streaming text stays
 * isolated from [sessions] until a turn commits.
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
    var runningSessionIDs by mutableStateOf<Set<String>>(emptySet())
        private set
    var streamingTexts by mutableStateOf<Map<String, String>>(emptyMap())
        private set
    var sessionErrors by mutableStateOf<Map<String, String>>(emptyMap())
        private set
    var sessionTransientStatuses by mutableStateOf<Map<String, String>>(emptyMap())
        private set
    var sessionApprovals by mutableStateOf<Map<String, LocalApproval>>(emptyMap())
        private set
    var sessionPendingQuestions by mutableStateOf<Map<String, InteractiveQuestion>>(emptyMap())
        private set
    private var draftError by mutableStateOf<String?>(null)
    var groups by mutableStateOf<List<LocalSessionGroup>>(emptyList())
    var catalogProviders by mutableStateOf<Map<String, List<LocalCatalogModel>>>(emptyMap())
        private set
    var catalogRefreshing by mutableStateOf(false)
        private set
    var providerBalances by mutableStateOf<Map<String, ProviderBalanceSnapshot>>(emptyMap())
        private set
    var providerBalanceErrors by mutableStateOf<Map<String, String>>(emptyMap())
        private set
    var providerBalanceLoading by mutableStateOf<Set<String>>(emptySet())
        private set
    var autoAllowTools by mutableStateOf(true)
    var mcpURL by mutableStateOf<String?>(null)
        private set
    var mcpTools by mutableStateOf<List<McpClient.Tool>>(emptyList())
        private set
    var mcpError by mutableStateOf<String?>(null)
        private set
    var chatSyncBusy by mutableStateOf(false)
        private set
    var chatSyncLastAt by mutableStateOf<Long?>(null)
        private set
    var chatSyncError by mutableStateOf<String?>(null)
        private set
    var fileSyncRevision by mutableIntStateOf(0)
        private set

    val workspace: File = File(context.filesDir, "LocalAgent/workspace")
    private val configFile = File(context.filesDir, "LocalAgent/config.json")
    private val configBox = KeystoreBox(context, File(context.filesDir, "LocalAgent/config.enc"))
    private val sessionsFile = File(context.filesDir, "LocalAgent/sessions.json")
    private val catalogFile = File(context.filesDir, "LocalAgent/model-catalog.json")
    private val syncMetaFile = File(context.filesDir, "LocalAgent/chat-sync-meta.json")
    private var catalogFetchedAt: Long = 0L
    private var syncMeta = LocalChatSyncMeta()
    interface ChatFileSyncTransport {
        suspend fun existingFiles(hashes: List<String>): Set<String>
        suspend fun uploadFile(sha256: String, name: String, mimeType: String, data: ByteArray): Boolean
        suspend fun downloadFile(sha256: String): ByteArray?
    }

    private var syncAccountKeyProvider: (suspend () -> String?)? = null
    private var syncTransport: (suspend (Long, List<HubChatGroupSync>, List<HubChatSessionSync>) -> HubChatSyncResult?)? = null
    private var syncFileTransport: ChatFileSyncTransport? = null
    private var syncDebounceJob: Job? = null
    private val syncLock = Mutex()

    private val sessionTasks = mutableMapOf<String, Job>()
    private val sessionCalls = mutableMapOf<String, Call>()
    private val sessionGenerations = mutableMapOf<String, Long>()
    private val sessionDecisions = mutableMapOf<String, CompletableDeferred<Boolean>>()
    private val sessionQuestionWaiters = mutableMapOf<String, CompletableDeferred<String>>()
    private val sessionWrittenFiles = mutableMapOf<String, MutableList<String>>()
    private val sessionGeneratedImages = mutableMapOf<String, MutableList<String>>()
    private val openaiRefreshLock = Mutex()
    private val openaiRefreshInFlight = mutableMapOf<String, CompletableDeferred<LocalProvider>>()
    private var mcp: McpClient? = null

    init {
        workspace.mkdirs()
        load()
        loadCachedCatalog()
    }

    val provider: LocalProvider
        get() = providers.firstOrNull { it.id == selectedID } ?: LocalProvider()

    val ready: Boolean get() = provider.ready

    val busy: Boolean
        get() = currentID?.let { it in runningSessionIDs } ?: false

    fun isSessionBusy(id: String): Boolean = id in runningSessionIDs

    val streamingText: String
        get() = currentID?.let { streamingTexts[it] }.orEmpty()

    val transientStatus: String?
        get() = currentID?.let { sessionTransientStatuses[it] }

    var error: String?
        get() = currentID?.let { sessionErrors[it] } ?: draftError
        set(value) {
            val id = currentID
            if (id != null) {
                sessionErrors = if (value == null) sessionErrors - id else sessionErrors + (id to value)
            } else {
                draftError = value
            }
        }

    val approval: LocalApproval?
        get() = currentID?.let { sessionApprovals[it] }

    val pendingQuestion: InteractiveQuestion?
        get() = currentID?.let { sessionPendingQuestions[it] }

    val messages: List<LocalMessage>
        get() = sessions.firstOrNull { it.id == currentID }?.messages ?: emptyList()

    /** True when the active session ended with a partial/existing assistant reply that can be continued seamlessly. */
    val canContinueLast: Boolean
        get() {
            if (busy || !ready) return false
            val session = sessions.firstOrNull { it.id == currentID } ?: return false
            val last = session.messages.lastOrNull() ?: return false
            return last.role == LocalMessage.Role.Assistant && last.text.isNotBlank()
        }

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

    private enum class ReasoningWireDialect {
        OpenaiResponses,
        GithubCopilot,
        CommandCode,
        VolcengineArk,
        Deepseek,
        Zhipu,
        Dashscope,
        OpenaiChat,
    }

    private fun reasoningDialect(target: LocalProvider): ReasoningWireDialect {
        when (target.authKind) {
            LocalProvider.AuthKind.OpenaiOAuth -> return ReasoningWireDialect.OpenaiResponses
            LocalProvider.AuthKind.GithubCopilotOAuth -> return ReasoningWireDialect.GithubCopilot
            LocalProvider.AuthKind.CommandCodeOAuth -> return ReasoningWireDialect.CommandCode
            LocalProvider.AuthKind.ApiKey -> Unit
        }
        val host = runCatching { URI(target.baseURL).host }.getOrNull()?.lowercase(Locale.ROOT)
            ?: target.baseURL.lowercase(Locale.ROOT)
        return when {
            host.contains("volces.com") || host.contains("miao.biz") -> ReasoningWireDialect.VolcengineArk
            host.contains("deepseek.com") -> ReasoningWireDialect.Deepseek
            host.contains("bigmodel.cn") -> ReasoningWireDialect.Zhipu
            host.contains("dashscope.aliyuncs.com") -> ReasoningWireDialect.Dashscope
            else -> ReasoningWireDialect.OpenaiChat
        }
    }

    private fun isClearlyNonReasoningModel(model: String): Boolean {
        val lower = model.trim().lowercase(Locale.ROOT)
        if (lower.isEmpty()) return true
        val leaf = lower.substringAfterLast('/')
        return listOf(
            "gpt-4o", "gpt-4.1", "gpt-4-", "gpt-3.5",
            "qwen-turbo", "qwen-long",
            "doubao-lite", "doubao-pro",
        ).any { leaf.startsWith(it) }
    }

    fun supportedReasoningEfforts(target: LocalProvider = provider): List<String> {
        // Explicit live capability list (including empty list for non-reasoning Copilot models)
        // always takes precedence over heuristics.
        if (target.modelReasoningEfforts.containsKey(target.model)) {
            return target.modelReasoningEfforts[target.model].orEmpty()
        }
        val modelLower = target.model.trim().lowercase(Locale.ROOT)
        if (modelLower.isEmpty()) return emptyList()
        val leaf = modelLower.substringAfterLast('/')
        return when (reasoningDialect(target)) {
            ReasoningWireDialect.OpenaiResponses -> when {
                isClearlyNonReasoningModel(leaf) -> emptyList()
                leaf.contains("codex-mini") || leaf.startsWith("o1") || leaf.startsWith("o3") || leaf.startsWith("o4") ->
                    listOf("low", "medium", "high")
                else -> listOf("low", "medium", "high", "xhigh")
            }
            ReasoningWireDialect.GithubCopilot, ReasoningWireDialect.CommandCode ->
                if (isClearlyNonReasoningModel(leaf)) emptyList() else listOf("low", "medium", "high")
            ReasoningWireDialect.VolcengineArk ->
                if (isClearlyNonReasoningModel(leaf)) emptyList() else listOf("minimal", "low", "medium", "high")
            ReasoningWireDialect.Deepseek -> when (leaf) {
                "deepseek-reasoner" -> emptyList()
                "deepseek-chat" -> listOf("none", "high")
                else -> listOf("none", "low", "high", "max")
            }
            ReasoningWireDialect.Zhipu -> listOf("none", "enabled")
            ReasoningWireDialect.Dashscope ->
                if (isClearlyNonReasoningModel(leaf)) emptyList() else listOf("none", "low", "medium", "high")
            ReasoningWireDialect.OpenaiChat -> {
                if (isClearlyNonReasoningModel(leaf)) return emptyList()
                val host = runCatching { URI(target.baseURL).host }.getOrNull()?.lowercase(Locale.ROOT)
                    ?: target.baseURL.lowercase(Locale.ROOT)
                if ((host.contains("openai.com") || host.contains("openrouter.ai")) &&
                    (leaf.startsWith("gpt-6") || leaf.startsWith("gpt-5.4") || leaf.startsWith("gpt-5.5") || leaf.startsWith("gpt-5.6"))
                ) {
                    listOf("low", "medium", "high", "xhigh")
                } else {
                    listOf("low", "medium", "high")
                }
            }
        }
    }

    fun effectiveReasoningEffort(target: LocalProvider = provider): String {
        val raw = target.reasoningEffort.trim()
        if (raw.isEmpty()) return ""
        val supported = supportedReasoningEfforts(target)
        return supported.firstOrNull { it.equals(raw, ignoreCase = true) } ?: ""
    }

    private fun applyReasoningParameters(payloadMap: MutableMap<String, JsonValue>, target: LocalProvider) {
        val effort = effectiveReasoningEffort(target)
        if (effort.isEmpty()) return
        when (reasoningDialect(target)) {
            ReasoningWireDialect.VolcengineArk -> {
                if (effort == "none" || effort == "minimal") {
                    payloadMap["thinking"] = JsonValue.obj("type" to JsonValue.of("disabled"))
                    payloadMap["reasoning_effort"] = JsonValue.of("minimal")
                } else {
                    payloadMap["thinking"] = JsonValue.obj("type" to JsonValue.of("enabled"))
                    payloadMap["reasoning_effort"] = JsonValue.of(effort)
                }
            }
            ReasoningWireDialect.Deepseek -> {
                if (effort == "none") {
                    payloadMap["thinking"] = JsonValue.obj("type" to JsonValue.of("disabled"))
                } else {
                    payloadMap["thinking"] = JsonValue.obj("type" to JsonValue.of("enabled"))
                    payloadMap["reasoning_effort"] = JsonValue.of(effort)
                }
            }
            ReasoningWireDialect.Zhipu -> {
                payloadMap["thinking"] = JsonValue.obj(
                    "type" to JsonValue.of(if (effort == "none") "disabled" else "enabled"),
                )
            }
            ReasoningWireDialect.Dashscope -> {
                when (effort) {
                    "none" -> payloadMap["enable_thinking"] = JsonValue.of(false)
                    "low" -> {
                        payloadMap["enable_thinking"] = JsonValue.of(true)
                        payloadMap["thinking_budget"] = JsonValue.of(2048)
                    }
                    "medium" -> {
                        payloadMap["enable_thinking"] = JsonValue.of(true)
                        payloadMap["thinking_budget"] = JsonValue.of(8192)
                    }
                    else -> {
                        payloadMap["enable_thinking"] = JsonValue.of(true)
                        payloadMap["thinking_budget"] = JsonValue.of(24576)
                    }
                }
            }
            ReasoningWireDialect.OpenaiResponses,
            ReasoningWireDialect.GithubCopilot,
            ReasoningWireDialect.CommandCode,
            ReasoningWireDialect.OpenaiChat -> {
                payloadMap["reasoning_effort"] = JsonValue.of(effort)
            }
        }
    }

    fun supportsServiceTier(target: LocalProvider = provider): Boolean {
        if (target.authKind == LocalProvider.AuthKind.OpenaiOAuth) return true
        val base = target.baseURL.trim().lowercase(Locale.ROOT)
        return base.contains("openai.com") || base.contains("chatgpt.com")
    }

    fun supportedServiceTiers(target: LocalProvider = provider): List<String> =
        if (target.authKind == LocalProvider.AuthKind.OpenaiOAuth) listOf("", "priority", "ultrafast")
        else listOf("", "priority", "flex")

    fun updateActiveReasoningEffort(effort: String) {
        val active = providers.firstOrNull { it.id == selectedID } ?: return
        save(active.copy(reasoningEffort = effort.trim()))
    }

    fun updateActiveServiceTier(tier: String) {
        val active = providers.firstOrNull { it.id == selectedID } ?: return
        save(active.copy(serviceTier = tier.trim()))
    }

    fun resetActiveProviderTuning() {
        val active = providers.firstOrNull { it.id == selectedID } ?: return
        save(active.copy(reasoningEffort = "", serviceTier = ""))
    }

    val composerModelLabel: String
        get() {
            val active = provider
            val baseName = displayName(active.model, active).ifBlank { active.model }
            if (baseName.isBlank()) return "配置本地模型"
            val parts = mutableListOf(baseName)
            val effectiveEffort = effectiveReasoningEffort(active)
            if (effectiveEffort.isNotBlank()) {
                parts += reasoningEffortLabel(effectiveEffort)
            }
            if (active.serviceTier.isNotBlank() && supportsServiceTier(active)) {
                parts += serviceTierLabel(active.serviceTier)
            }
            return parts.joinToString(" · ")
        }

    suspend fun refreshModelCatalog(force: Boolean = false) {
        if (catalogRefreshing) return
        val pids = LocalPresets.all.mapNotNull { it.catalogProviderID }.toSet()
        val now = System.currentTimeMillis() / 1000L
        val hasAllTracked = pids.all { catalogProviders.containsKey(it) }
        if (!force && hasAllTracked && now - catalogFetchedAt < 6L * 3600L) return
        catalogRefreshing = true
        try {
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

    /**
     * Serializes OpenAI OAuth token refreshes per provider ID so concurrent callers
     * (background model sync + active chat turn) never replay OpenAI's single-use rotating
     * `refresh_token`, and persists the rotated credentials immediately before returning.
     */
    private suspend fun ensureFreshOpenAIToken(providerID: String, force: Boolean = false): LocalProvider {
        val current = providers.firstOrNull { it.id == providerID } ?: return provider
        if (current.authKind != LocalProvider.AuthKind.OpenaiOAuth || current.oauthRefreshToken.isBlank()) {
            return current
        }
        val nowSec = System.currentTimeMillis() / 1000L
        val needsRefresh = force || (current.oauthExpiresAt > 0L && nowSec + 120L >= current.oauthExpiresAt)
        if (!needsRefresh) return current

        var ownerDeferred: CompletableDeferred<LocalProvider>? = null
        val waitDeferred: CompletableDeferred<LocalProvider> = openaiRefreshLock.withLock {
            val existing = openaiRefreshInFlight[providerID]
            if (existing != null) {
                existing
            } else {
                val created = CompletableDeferred<LocalProvider>()
                openaiRefreshInFlight[providerID] = created
                ownerDeferred = created
                created
            }
        }
        val owned = ownerDeferred ?: return waitDeferred.await()

        return try {
            val latest = providers.firstOrNull { it.id == providerID } ?: current
            val refreshToken = latest.oauthRefreshToken
            val accountID = latest.oauthAccountID
            val refreshed = LocalOAuthClient.refreshOpenAIToken(refreshToken, accountID)
            val updated = withContext(Dispatchers.Main.immediate) {
                val base = providers.firstOrNull { it.id == providerID } ?: latest
                val next = base.copy(
                    apiKey = refreshed.accessToken,
                    oauthRefreshToken = refreshed.refreshToken.ifBlank { base.oauthRefreshToken },
                    oauthExpiresAt = refreshed.expiresAt,
                    oauthAccountID = refreshed.accountID.ifBlank { base.oauthAccountID },
                )
                save(next)
                next
            }
            owned.complete(updated)
            updated
        } catch (t: Throwable) {
            owned.completeExceptionally(t)
            throw t
        } finally {
            openaiRefreshLock.withLock {
                if (openaiRefreshInFlight[providerID] === owned) {
                    openaiRefreshInFlight.remove(providerID)
                }
            }
        }
    }

    suspend fun refreshActiveOAuthModels() {
        val current = provider
        if (!current.isOAuth || current.apiKey.isBlank()) return
        runCatching {
            val fetched = when (current.authKind) {
                LocalProvider.AuthKind.GithubCopilotOAuth -> LocalOAuthClient.fetchCopilotModels(current.apiKey)
                LocalProvider.AuthKind.OpenaiOAuth -> {
                    val active = runCatching { ensureFreshOpenAIToken(current.id, force = false) }.getOrDefault(current)
                    LocalOAuthClient.fetchOpenAICodexModels(active.apiKey, active.oauthAccountID)
                }
                LocalProvider.AuthKind.CommandCodeOAuth -> LocalOAuthClient.fetchCommandCodeModels(current.apiKey)
                LocalProvider.AuthKind.ApiKey -> CodexModelsResult(emptyList(), emptyMap(), emptyMap())
            }
            if (fetched.ids.isNotEmpty() || fetched.names.isNotEmpty() || fetched.efforts.isNotEmpty()) {
                val latest = providers.firstOrNull { it.id == current.id } ?: current
                val mergedNames = latest.modelNames + fetched.names
                val mergedEfforts = latest.modelReasoningEfforts + fetched.efforts
                val nextModel = latest.model.ifBlank { fetched.ids.firstOrNull().orEmpty() }
                val candidate = latest.copy(
                    model = nextModel,
                    availableModels = if (fetched.ids.isNotEmpty()) fetched.ids else latest.availableModels,
                    modelNames = mergedNames,
                    modelReasoningEfforts = mergedEfforts,
                )
                save(candidate.copy(reasoningEffort = effectiveReasoningEffort(candidate)))
            }
        }
    }

    fun balanceKind(item: LocalProvider): ProviderBalanceKind =
        ProviderBalance.detectKind(
            authKindWire = item.authKind.wire,
            baseUrl = item.baseURL,
            isManagedMiaoWallet = item.id == MANAGED_MIAO_WALLET_PROVIDER_ID,
        )

    suspend fun refreshProviderBalance(providerID: String, force: Boolean = false) {
        if (providerID in providerBalanceLoading) return
        val initial = providers.firstOrNull { it.id == providerID } ?: return
        val kind = balanceKind(initial)
        if (kind == ProviderBalanceKind.MiaoWallet) return
        if (!ProviderBalance.supportsLiveQuery(kind)) {
            providerBalances = providerBalances + (providerID to ProviderBalance.consoleOnlySnapshot(kind, initial.baseURL))
            providerBalanceErrors = providerBalanceErrors - providerID
            return
        }
        val cached = providerBalances[providerID]
        if (!force && cached != null && System.currentTimeMillis() - cached.fetchedAtMillis < 90_000L) {
            return
        }
        providerBalanceLoading = providerBalanceLoading + providerID
        providerBalanceErrors = providerBalanceErrors - providerID
        try {
            var active = initial
            if (active.authKind == LocalProvider.AuthKind.OpenaiOAuth) {
                active = runCatching { ensureFreshOpenAIToken(providerID, force = false) }.getOrDefault(active)
            }
            val snap = try {
                ProviderBalance.fetch(
                    kind = kind,
                    baseUrl = active.baseURL,
                    apiKey = active.apiKey,
                    oauthAccountId = active.oauthAccountID,
                )
            } catch (err: ProviderBalanceException) {
                if (err.kind == ProviderBalanceException.Kind.UNAUTHORIZED &&
                    active.authKind == LocalProvider.AuthKind.OpenaiOAuth &&
                    active.oauthRefreshToken.isNotBlank()
                ) {
                    val refreshed = ensureFreshOpenAIToken(providerID, force = true)
                    ProviderBalance.fetch(
                        kind = kind,
                        baseUrl = refreshed.baseURL,
                        apiKey = refreshed.apiKey,
                        oauthAccountId = refreshed.oauthAccountID,
                    )
                } else {
                    throw err
                }
            }
            providerBalances = providerBalances + (providerID to snap)
            providerBalanceErrors = providerBalanceErrors - providerID
        } catch (err: ProviderBalanceException) {
            providerBalanceErrors = providerBalanceErrors + (providerID to err.userMessage)
        } catch (t: Throwable) {
            providerBalanceErrors = providerBalanceErrors + (providerID to "余额查询失败：${t.message ?: "请稍后重试"}")
        } finally {
            providerBalanceLoading = providerBalanceLoading - providerID
        }
    }

    fun applyManagedMiaoWallet(snapshot: MiaoWalletSnapshot) {
        val existing = providers.firstOrNull { it.id == MANAGED_MIAO_WALLET_PROVIDER_ID }
        val models = snapshot.models.ifEmpty { listOf("deepseek-v4-1-flash-261214") }
        val chosenModel = existing?.model?.takeIf { it.isNotBlank() && it in models }
            ?: models.firstOrNull().orEmpty()
        val updated = LocalProvider(
            id = MANAGED_MIAO_WALLET_PROVIDER_ID,
            name = snapshot.displayName.ifBlank { "miao.biz 钱包" },
            baseURL = snapshot.baseUrl,
            apiKey = snapshot.apiKey,
            model = chosenModel,
            authKind = LocalProvider.AuthKind.ApiKey,
            availableModels = models,
            modelNames = existing?.modelNames ?: emptyMap(),
            reasoningEffort = existing?.reasoningEffort ?: "",
            serviceTier = existing?.serviceTier ?: "",
            modelReasoningEfforts = existing?.modelReasoningEfforts ?: emptyMap(),
        )
        val hadReady = ready
        save(updated)
        if (!hadReady) {
            select(updated.id)
        }
    }

    fun removeManagedMiaoWallet() {
        if (providers.any { it.id == MANAGED_MIAO_WALLET_PROVIDER_ID }) {
            remove(MANAGED_MIAO_WALLET_PROVIDER_ID)
        }
    }

    fun save(next: LocalProvider) {
        val sanitized = if (next.model.isNotBlank()) {
            next.copy(reasoningEffort = effectiveReasoningEffort(next))
        } else {
            next
        }
        providers = if (providers.any { it.id == sanitized.id }) {
            providers.map { if (it.id == sanitized.id) sanitized else it }
        } else {
            providers + sanitized
        }
        if (selectedID == null) selectedID = sanitized.id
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

    /** Starts an unsaved blank draft without stopping any background session or polluting `sessions.json`. */
    fun newSession(groupID: String? = null) {
        draftError = null
        draftGroupID = groupID?.takeIf { id -> groups.any { it.id == id } }
        currentID = null
    }

    /** Switches the visible session without interrupting any active background runs. */
    fun selectSession(id: String) {
        if (sessions.none { it.id == id }) return
        draftGroupID = null
        draftError = null
        currentID = id
    }

    fun renameSession(id: String, title: String) {
        val now = System.currentTimeMillis()
        sessions = sessions.map { if (it.id == id) it.copy(title = title.trim(), updated = now) else it }
        markSessionDirty(id)
        persist()
        scheduleChatSync()
    }

    val activeSessions: List<LocalSession>
        get() = sessions.filterNot { it.isArchived }

    val archivedSessions: List<LocalSession>
        get() = sessions.filter { it.isArchived }.sortedByDescending { it.archivedAt ?: it.updated }

    fun archiveSession(id: String) {
        val now = System.currentTimeMillis()
        if (sessions.none { it.id == id }) return
        stop(id)
        sessions = sessions.map { if (it.id == id) it.copy(archivedAt = now, updated = now) else it }
        if (currentID == id) {
            currentID = activeSessions.firstOrNull()?.id
            draftGroupID = null
        }
        markSessionDirty(id)
        persist()
        scheduleChatSync()
    }

    fun unarchiveSession(id: String) {
        val now = System.currentTimeMillis()
        if (sessions.none { it.id == id }) return
        sessions = sessions.map { if (it.id == id) it.copy(archivedAt = null, updated = now) else it }
        markSessionDirty(id)
        persist()
        scheduleChatSync()
    }

    fun deleteSession(id: String) {
        stop(id)
        sessions = sessions.filterNot { it.id == id }
        sessionErrors = sessionErrors - id
        sessionTransientStatuses = sessionTransientStatuses - id
        streamingTexts = streamingTexts - id
        if (currentID == id) {
            currentID = activeSessions.firstOrNull()?.id
            draftGroupID = null
        }
        markSessionDeleted(id)
        persist()
        scheduleChatSync()
    }

    fun clear() {
        val id = currentID ?: return
        stop(id)
        val prevGroup = sessions.firstOrNull { it.id == id }?.groupID
        sessions = sessions.filterNot { it.id == id }
        sessionErrors = sessionErrors - id
        sessionTransientStatuses = sessionTransientStatuses - id
        streamingTexts = streamingTexts - id
        currentID = null
        draftGroupID = prevGroup
        markSessionDeleted(id)
        persist()
        scheduleChatSync()
    }

    fun send(
        text: String,
        images: List<String> = emptyList(),
        attachments: List<LocalDraftAttachment> = emptyList(),
    ) {
        val prompt = text.trim()
        val limitedAttachments = attachments.take(LocalImages.MAX_ATTACHMENTS)
        val mergedImages = mutableListOf<String>()
        val mergedModelImages = mutableListOf<String>()
        val mergedFiles = mutableListOf<String>()
        val contextBlocks = mutableListOf<String>()
        var contextChars = 0

        for (img in images.take(LocalImages.MAX_IMAGES)) {
            if (mergedImages.size < LocalImages.MAX_ATTACHMENTS) mergedImages += img
        }
        for (att in limitedAttachments) {
            when (att.kind) {
                LocalDraftAttachment.Kind.Image -> {
                    att.imageBase64?.let { mergedImages += it }
                    att.workspacePath?.let { relPath ->
                        val note = "[用户上传图片：${att.name}（原图工作区路径：$relPath）]"
                        if (contextChars + note.length <= LocalImages.MAX_ATTACHMENT_CONTEXT_CHARS) {
                            contextBlocks += note
                            contextChars += note.length
                        }
                    }
                }
                LocalDraftAttachment.Kind.Video -> {
                    att.workspacePath?.let { mergedFiles += it }
                    mergedModelImages.addAll(att.modelImages)
                    val note = "[用户上传视频：${att.name}，已保存至 ${att.workspacePath ?: "uploads/"}，并附带 ${att.modelImages.size} 张关键帧截图]"
                    if (contextChars + note.length <= LocalImages.MAX_ATTACHMENT_CONTEXT_CHARS) {
                        contextBlocks += note
                        contextChars += note.length
                    }
                }
                LocalDraftAttachment.Kind.File -> {
                    att.workspacePath?.let { mergedFiles += it }
                    if (att.modelImages.isNotEmpty()) {
                        mergedModelImages.addAll(att.modelImages)
                    }
                    val extracted = att.extractedText?.trim().orEmpty()
                    val visualNote = if (att.modelImages.isNotEmpty()) {
                        " | 扫描版 PDF（已自动渲染前 ${att.modelImages.size} 页图片供查看）"
                    } else {
                        ""
                    }
                    val header = "[用户上传文件：${att.name}（路径：${att.workspacePath ?: att.name}$visualNote）]"
                    val block = if (extracted.isNotEmpty()) {
                        val remaining = (LocalImages.MAX_ATTACHMENT_CONTEXT_CHARS - contextChars - header.length - 8).coerceAtLeast(0)
                        if (remaining > 200) "$header\n${extracted.take(remaining)}" else header
                    } else {
                        "$header（已保存到工作区，可用工具读取或处理）"
                    }
                    if (contextChars + block.length <= LocalImages.MAX_ATTACHMENT_CONTEXT_CHARS) {
                        contextBlocks += block
                        contextChars += block.length
                    }
                }
            }
        }

        val hasAnyPayload = prompt.isNotEmpty() || mergedImages.isNotEmpty() || mergedFiles.isNotEmpty()
        if (!hasAnyPayload || busy || !ready) return

        val displayPrompt = prompt.ifEmpty { buildAttachmentPlaceholder(mergedImages.size, limitedAttachments) }
        val now = System.currentTimeMillis()
        val userMsg = LocalMessage(
            role = LocalMessage.Role.User,
            text = displayPrompt,
            images = mergedImages.take(LocalImages.MAX_ATTACHMENTS),
            files = mergedFiles.distinct(),
            modelImages = mergedModelImages.take(LocalImages.MAX_ATTACHMENTS),
            attachmentContext = contextBlocks.joinToString("\n\n").takeIf { it.isNotBlank() },
            createdAtMs = now,
        )

        val targetSessionID: String
        val activeID = currentID
        if (activeID == null || sessions.none { it.id == activeID }) {
            val fresh = LocalSession(
                title = displayPrompt.take(30),
                messages = listOf(userMsg),
                updated = now,
                groupID = draftGroupID,
                created = now,
                lastInputAt = now,
            )
            sessions = listOf(fresh) + sessions
            currentID = fresh.id
            draftGroupID = null
            draftError = null
            targetSessionID = fresh.id
        } else {
            targetSessionID = activeID
            sessionErrors = sessionErrors - targetSessionID
            updateMessages(targetSessionID, markUserInput = true) { it.add(userMsg) }
        }
        persist()
        markSessionDirty(targetSessionID)
        startRun(targetSessionID)
    }

    fun retryLast() {
        val targetID = currentID ?: return
        if (isSessionBusy(targetID) || !ready) return
        val session = sessions.firstOrNull { it.id == targetID } ?: return
        val list = session.messages.toMutableList()
        while (list.isNotEmpty() && list.last().role != LocalMessage.Role.User) list.removeAt(list.size - 1)
        if (list.none { it.role == LocalMessage.Role.User }) return
        replaceMessages(targetID, list, markUserInput = false)
        persist()
        markSessionDirty(targetID)
        sessionErrors = sessionErrors - targetID
        startRun(targetID)
    }

    /** Seamlessly continues from the tail of the last assistant message without losing already-generated text. */
    fun continueLast() {
        val targetID = currentID ?: return
        if (isSessionBusy(targetID) || !ready) return
        val session = sessions.firstOrNull { it.id == targetID } ?: return
        val last = session.messages.lastOrNull() ?: return
        if (last.role != LocalMessage.Role.Assistant) return
        val partial = last.text
        if (partial.isBlank()) {
            retryLast()
            return
        }
        val preservedFiles = last.files
        val trimmed = session.messages.dropLast(1).toMutableList()
        replaceMessages(targetID, trimmed, markUserInput = false)
        streamingTexts = streamingTexts + (targetID to partial)
        sessionErrors = sessionErrors - targetID
        startRun(
            sessionID = targetID,
            initialContinuationPrefix = partial,
            initialWrittenFiles = preservedFiles,
        )
    }

    /**
     * Rewinds the active session before [before] so the user can edit & resend that prompt.
     * Works even while the session is busy (cancelling it first) and restores attached images/files.
     */
    fun rewind(before: String): LocalRewindDraft? {
        val targetID = currentID ?: return null
        if (isSessionBusy(targetID)) stop(targetID)
        val session = sessions.firstOrNull { it.id == targetID } ?: return null
        val position = session.messages.indexOfFirst { it.id == before }
        if (position < 0) return null
        val targetMsg = session.messages[position]
        val restoredAttachments = mutableListOf<LocalDraftAttachment>()
        for ((idx, b64) in targetMsg.images.withIndex()) {
            restoredAttachments += LocalDraftAttachment(
                kind = LocalDraftAttachment.Kind.Image,
                name = "image_${idx + 1}.jpg",
                imageBase64 = b64,
                sizeBytes = (b64.length * 3L) / 4L,
            )
        }
        for (rel in targetMsg.files) {
            val file = runCatching { resolve(rel) }.getOrNull()?.takeIf { it.isFile }
            val name = file?.name ?: rel.substringAfterLast('/')
            val ext = name.substringAfterLast('.', "").lowercase(Locale.ROOT)
            val isVideo = ext in setOf("mp4", "mov", "m4v", "webm", "mkv", "avi", "3gp")
            restoredAttachments += LocalDraftAttachment(
                kind = if (isVideo) LocalDraftAttachment.Kind.Video else LocalDraftAttachment.Kind.File,
                name = name,
                imageBase64 = if (isVideo) targetMsg.modelImages.firstOrNull() else null,
                modelImages = if (isVideo) targetMsg.modelImages else emptyList(),
                workspacePath = rel,
                extractedText = if (!isVideo && file != null) LocalImages.extractDocumentText(file) else null,
                sizeBytes = file?.length() ?: 0L,
            )
        }
        val cleanedText = if (isSyntheticAttachmentPlaceholder(targetMsg.text) && restoredAttachments.isNotEmpty()) {
            ""
        } else {
            targetMsg.text
        }
        val next = session.messages.subList(0, position).toMutableList()
        if (next.isEmpty()) {
            draftGroupID = session.groupID
            sessions = sessions.filterNot { it.id == session.id }
            currentID = null
            markSessionDeleted(session.id)
        } else {
            replaceMessages(session.id, next, markUserInput = false)
            markSessionDirty(session.id)
        }
        sessionErrors = sessionErrors - session.id
        sessionTransientStatuses = sessionTransientStatuses - session.id
        streamingTexts = streamingTexts - session.id
        persist()
        scheduleChatSync()
        return LocalRewindDraft(text = cleanedText, attachments = restoredAttachments)
    }

    fun stop(targetSessionID: String? = currentID) {
        val id = targetSessionID ?: return
        sessionGenerations[id] = (sessionGenerations[id] ?: 0L) + 1L
        sessionDecisions.remove(id)?.complete(false)
        sessionApprovals = sessionApprovals - id
        sessionQuestionWaiters.remove(id)?.complete("User cancelled.")
        sessionPendingQuestions = sessionPendingQuestions - id
        sessionTasks.remove(id)?.cancel()
        sessionCalls.remove(id)?.cancel()
        sessionTransientStatuses = sessionTransientStatuses - id
        runningSessionIDs = runningSessionIDs - id
        val written = sessionWrittenFiles.remove(id)?.distinct().orEmpty()
        val images = sessionGeneratedImages.remove(id)?.distinct().orEmpty()
        commitStreamingDraftIfNeeded(id, written, images)
    }

    fun resolve(approved: Boolean) {
        val id = currentID ?: return
        sessionApprovals = sessionApprovals - id
        sessionDecisions.remove(id)?.complete(approved)
    }

    private fun isGenerationActive(sessionID: String, generation: Long): Boolean =
        sessionGenerations[sessionID] == generation

    private fun startRun(
        sessionID: String,
        initialContinuationPrefix: String? = null,
        initialWrittenFiles: List<String> = emptyList(),
    ) {
        sessionTasks.remove(sessionID)?.cancel()
        sessionCalls.remove(sessionID)?.cancel()
        val generation = (sessionGenerations[sessionID] ?: 0L) + 1L
        sessionGenerations[sessionID] = generation
        sessionErrors = sessionErrors - sessionID
        sessionTransientStatuses = sessionTransientStatuses - sessionID
        runningSessionIDs = runningSessionIDs + sessionID
        sessionWrittenFiles[sessionID] = initialWrittenFiles.toMutableList()
        sessionGeneratedImages[sessionID] = mutableListOf()
        sessionTasks[sessionID] = scope.launch {
            var completedNormally = false
            try {
                run(
                    generation = generation,
                    sessionID = sessionID,
                    initialContinuationPrefix = initialContinuationPrefix,
                )
                completedNormally = true
            } finally {
                if (isGenerationActive(sessionID, generation)) {
                    sessionTransientStatuses = sessionTransientStatuses - sessionID
                    runningSessionIDs = runningSessionIDs - sessionID
                    sessionTasks.remove(sessionID)
                    sessionCalls.remove(sessionID)
                    if (completedNormally && sessionErrors[sessionID].isNullOrBlank()) {
                        val finished = sessions.firstOrNull { it.id == sessionID }
                        val lastAssistant = finished?.messages?.lastOrNull()
                        if (finished != null && lastAssistant?.role == LocalMessage.Role.Assistant) {
                            TaskNotifier.notifyLocalCompleted(
                                context = context,
                                sessionId = sessionID,
                                title = finished.title,
                                preview = lastAssistant.text,
                            )
                        }
                    }
                    markSessionDirty(sessionID)
                    scheduleChatSync(delayMs = 800L)
                }
            }
        }
    }

    private fun commitStreamingDraftIfNeeded(
        sessionID: String,
        files: List<String>,
        images: List<String> = emptyList(),
    ) {
        val draftText = streamingTexts[sessionID]
        streamingTexts = streamingTexts - sessionID
        if (draftText.isNullOrBlank() && files.isEmpty() && images.isEmpty()) return
        updateMessages(sessionID, markUserInput = false) { list ->
            list.add(
                LocalMessage(
                    role = LocalMessage.Role.Assistant,
                    text = draftText.orEmpty(),
                    images = images,
                    files = files,
                    createdAtMs = System.currentTimeMillis(),
                ),
            )
        }
        persist()
    }

    private suspend fun run(
        generation: Long,
        sessionID: String,
        initialContinuationPrefix: String? = null,
    ) {
        var continuationPrefix = initialContinuationPrefix
        var lastToolSignature: String? = null
        var consecutiveRepeatCount = 0
        repeat(16) {
            if (!isGenerationActive(sessionID, generation)) return
            val reply = try {
                completeWithRetry(generation, sessionID, continuationPrefix)
            } catch (_: CancellationException) {
                return
            } catch (failure: Throwable) {
                if (!isGenerationActive(sessionID, generation)) return
                val partialFiles = sessionWrittenFiles.remove(sessionID)?.distinct().orEmpty()
                val partialImages = sessionGeneratedImages.remove(sessionID)?.distinct().orEmpty()
                commitStreamingDraftIfNeeded(sessionID, partialFiles, partialImages)
                sessionErrors = sessionErrors + (sessionID to message(failure))
                return
            }
            continuationPrefix = null
            if (!isGenerationActive(sessionID, generation)) return
            if (reply.tools.isEmpty()) {
                val attachedFiles = sessionWrittenFiles.remove(sessionID)?.distinct().orEmpty()
                val attachedImages = sessionGeneratedImages.remove(sessionID)?.distinct().orEmpty()
                streamingTexts = streamingTexts - sessionID
                val finalText = reply.text.ifBlank { context.getString(R.string.local_error_empty_reply) }
                updateMessages(sessionID, markUserInput = false) {
                    it.add(
                        LocalMessage(
                            role = LocalMessage.Role.Assistant,
                            text = finalText,
                            images = attachedImages,
                            files = attachedFiles,
                            createdAtMs = System.currentTimeMillis(),
                        ),
                    )
                }
                persist()
                return
            }
            // If the model emitted prose before calling tools, commit it so it isn't lost.
            if (reply.text.isNotBlank()) {
                streamingTexts = streamingTexts - sessionID
                updateMessages(sessionID, markUserInput = false) {
                    it.add(LocalMessage(role = LocalMessage.Role.Assistant, text = reply.text, createdAtMs = System.currentTimeMillis()))
                }
                persist()
            } else {
                streamingTexts = streamingTexts - sessionID
            }
            for (tool in reply.tools) {
                if (!isGenerationActive(sessionID, generation)) return
                val signature = "${tool.name}|${tool.arguments.trim()}"
                if (signature == lastToolSignature) {
                    consecutiveRepeatCount += 1
                } else {
                    lastToolSignature = signature
                    consecutiveRepeatCount = 1
                }
                if (consecutiveRepeatCount >= 3) {
                    updateMessages(sessionID, markUserInput = false) {
                        it.add(
                            LocalMessage(
                                role = LocalMessage.Role.Tool,
                                text = "你已连续多次用完全相同的参数调用 ${tool.name} 且结果未变化，请不要再重复调用，请直接向用户说明情况或改用其他工具。",
                                toolName = tool.name,
                                createdAtMs = System.currentTimeMillis(),
                            ),
                        )
                    }
                    persist()
                    continue
                }
                perform(sessionID, tool)
            }
        }
        if (!isGenerationActive(sessionID, generation)) return
        val attachedFiles = sessionWrittenFiles.remove(sessionID)?.distinct().orEmpty()
        val attachedImages = sessionGeneratedImages.remove(sessionID)?.distinct().orEmpty()
        streamingTexts = streamingTexts - sessionID
        updateMessages(sessionID, markUserInput = false) {
            it.add(
                LocalMessage(
                    role = LocalMessage.Role.Assistant,
                    text = context.getString(R.string.local_tool_limit),
                    images = attachedImages,
                    files = attachedFiles,
                    createdAtMs = System.currentTimeMillis(),
                ),
            )
        }
        persist()
    }

    private data class ToolCall(val id: String, val name: String, val arguments: String)
    private data class Reply(
        val text: String,
        val tools: List<ToolCall>,
        val truncatedByLength: Boolean = false,
    )

    private suspend fun completeWithRetry(
        generation: Long,
        sessionID: String,
        initialContinuationPrefix: String?,
    ): Reply {
        var accumulated = initialContinuationPrefix.orEmpty()
        var preTokenAttempts = 0
        var continuations = 0
        var useFreshConnection = false

        while (true) {
            if (!isGenerationActive(sessionID, generation)) throw CancellationException()
            val prefixForAttempt = accumulated.takeIf { it.isNotEmpty() }
            try {
                val part = completeSingle(
                    generation = generation,
                    sessionID = sessionID,
                    continuationPrefix = prefixForAttempt,
                    freshConnection = useFreshConnection,
                )
                sessionTransientStatuses = sessionTransientStatuses - sessionID
                if (part.tools.isNotEmpty()) {
                    val mergedText = if (prefixForAttempt != null) mergeContinuation(prefixForAttempt, part.text) else part.text
                    return Reply(text = mergedText, tools = part.tools)
                }
                val combined = if (prefixForAttempt != null) mergeContinuation(prefixForAttempt, part.text) else part.text
                if (part.truncatedByLength && continuations < MAX_AUTO_CONTINUATIONS && combined.isNotBlank()) {
                    accumulated = combined
                    continuations += 1
                    useFreshConnection = false
                    streamingTexts = streamingTexts + (sessionID to accumulated)
                    sessionTransientStatuses = sessionTransientStatuses + (sessionID to "内容较长，正在无缝续写（$continuations/$MAX_AUTO_CONTINUATIONS）…")
                    continue
                }
                return Reply(text = combined, tools = emptyList())
            } catch (cancel: CancellationException) {
                throw cancel
            } catch (failure: Throwable) {
                if (!isGenerationActive(sessionID, generation)) throw CancellationException()
                val currentLive = streamingTexts[sessionID].orEmpty()
                if (currentLive.length > accumulated.length) {
                    accumulated = currentLive
                }
                val retryable = isRetryableFailure(failure)
                if (accumulated.isNotEmpty() && retryable && continuations < MAX_AUTO_CONTINUATIONS) {
                    continuations += 1
                    useFreshConnection = true
                    sessionTransientStatuses = sessionTransientStatuses + (sessionID to "连接波动，正在从断点自动续写（$continuations/$MAX_AUTO_CONTINUATIONS）…")
                    delay(1200L * continuations)
                    continue
                }
                if (accumulated.isEmpty() && retryable && preTokenAttempts < MAX_PRE_TOKEN_RETRIES) {
                    preTokenAttempts += 1
                    useFreshConnection = true
                    sessionTransientStatuses = sessionTransientStatuses + (sessionID to "网络波动，正在自动重试（$preTokenAttempts/$MAX_PRE_TOKEN_RETRIES）…")
                    delay(800L * preTokenAttempts)
                    continue
                }
                sessionTransientStatuses = sessionTransientStatuses - sessionID
                throw failure
            }
        }
    }

    private suspend fun completeSingle(
        generation: Long,
        sessionID: String,
        continuationPrefix: String?,
        freshConnection: Boolean,
    ): Reply {
        var active = provider
        if (active.authKind == LocalProvider.AuthKind.OpenaiOAuth) {
            active = ensureFreshOpenAIToken(active.id, force = false)
            return try {
                completeOpenAIResponses(active, generation, sessionID, continuationPrefix, freshConnection)
            } catch (err: LocalAgentException) {
                if (err.statusCode == 401 && active.oauthRefreshToken.isNotBlank()) {
                    val refreshed = ensureFreshOpenAIToken(active.id, force = true)
                    completeOpenAIResponses(refreshed, generation, sessionID, continuationPrefix, freshConnection = true)
                } else {
                    throw err
                }
            }
        }
        return completeChatCompletions(active, generation, sessionID, continuationPrefix, freshConnection)
    }

    private suspend fun completeChatCompletions(
        current: LocalProvider,
        generation: Long,
        sessionID: String,
        continuationPrefix: String?,
        freshConnection: Boolean,
    ): Reply = withContext(Dispatchers.IO) {
        val endpoint = endpoint(current)
        val payloadMap = linkedMapOf<String, JsonValue>(
            "model" to JsonValue.of(current.model),
            "messages" to JsonValue.Arr(wireMessages(sessionID, continuationPrefix)),
            "tools" to JsonValue.Arr(toolDefinitions()),
            "stream" to JsonValue.of(true),
        )
        applyReasoningParameters(payloadMap, current)
        val tier = current.serviceTier.trim()
        if (tier.isNotEmpty() && supportsServiceTier(current)) {
            payloadMap["service_tier"] = JsonValue.of(tier)
        }
        val body = CanonicalJson.encodeBytes(JsonValue.Obj(payloadMap))
        val reqBuilder = Request.Builder()
            .url(endpoint)
            .post(body.toRequestBody("application/json".toMediaType()))
            .header("Authorization", "Bearer " + current.apiKey)
            .header("Content-Type", "application/json")
            .header("Accept", "text/event-stream")
            .header("Cache-Control", "no-cache")
        if (current.authKind == LocalProvider.AuthKind.GithubCopilotOAuth) {
            reqBuilder.header("X-GitHub-Api-Version", "2026-06-01")
            reqBuilder.header("User-Agent", "miao/android")
            reqBuilder.header("Openai-Intent", "conversation-edits")
        } else if (current.authKind == LocalProvider.AuthKind.CommandCodeOAuth) {
            reqBuilder.header("x-command-code-version", LocalOAuthClient.COMMAND_CODE_CLI_VERSION)
        }
        val http = if (freshConnection) freshStreamingClient() else streamingClient
        val activeCall = http.newCall(reqBuilder.build())
        withContext(Dispatchers.Main.immediate) {
            if (!isGenerationActive(sessionID, generation)) {
                activeCall.cancel()
                throw CancellationException()
            }
            sessionCalls[sessionID] = activeCall
        }

        val textBuf = StringBuilder()
        val builders = linkedMapOf<Int, MutableToolBuilder>()
        var lastFlushMs = 0L
        var finishReason: String? = null
        var sawAnyDelta = false

        suspend fun flushLive(force: Boolean) {
            val now = System.currentTimeMillis()
            if (!force && now - lastFlushMs < STREAM_FLUSH_MS) return
            lastFlushMs = now
            val chunk = textBuf.toString()
            val display = if (continuationPrefix != null) mergeContinuation(continuationPrefix, chunk) else chunk
            withContext(Dispatchers.Main.immediate) {
                if (isGenerationActive(sessionID, generation)) {
                    streamingTexts = streamingTexts + (sessionID to display)
                }
            }
        }

        try {
            activeCall.execute().use { response ->
                if (!response.isSuccessful) {
                    val preview = response.body?.bytes()?.take(400)?.toByteArray()?.toString(Charsets.UTF_8) ?: ""
                    val retryable = response.code == 429 || response.code == 408 || response.code >= 500
                    throw LocalAgentException(
                        context.getString(R.string.local_error_provider_status, response.code, preview),
                        retryable = retryable,
                        statusCode = response.code,
                    )
                }
                val source = response.body?.source()
                    ?: throw LocalAgentException(context.getString(R.string.local_error_unparseable_response))
                while (!source.exhausted()) {
                    if (!isGenerationActive(sessionID, generation)) break
                    val line = source.readUtf8Line() ?: break
                    if (!line.startsWith("data:")) continue
                    val payload = line.substring(5).trim()
                    if (payload == "[DONE]") break
                    if (payload.isEmpty()) continue
                    val value = try {
                        CanonicalJson.parse(payload)
                    } catch (_: JsonParseException) {
                        continue
                    }
                    value["error"]?.let { errObj ->
                        val msg = errObj["message"]?.string ?: CanonicalJson.encode(errObj)
                        throw LocalAgentException(msg, retryable = true)
                    }
                    val choice = value["choices"]?.array?.firstOrNull() ?: continue
                    choice["finish_reason"]?.string?.takeIf { it.isNotBlank() }?.let { finishReason = it }
                    val delta = choice["delta"] ?: continue
                    val piece = delta["content"]?.string
                    if (!piece.isNullOrEmpty()) {
                        textBuf.append(piece)
                        val firstToken = !sawAnyDelta
                        sawAnyDelta = true
                        flushLive(force = firstToken)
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
            if (textBuf.isNotEmpty()) {
                runCatching { flushLive(force = true) }
            }
            withContext(Dispatchers.Main.immediate) {
                if (sessionCalls[sessionID] === activeCall) sessionCalls.remove(sessionID)
            }
        }

        val tools = builders.entries.sortedBy { it.key }.mapNotNull { (_, b) ->
            if (b.name.isBlank()) null
            else ToolCall(
                id = b.id ?: UUID.randomUUID().toString(),
                name = b.name,
                arguments = b.arguments.toString().trim().ifEmpty { "{}" },
            )
        }
        Reply(
            text = textBuf.toString(),
            tools = tools,
            truncatedByLength = finishReason == "length",
        )
    }

    private suspend fun completeOpenAIResponses(
        active: LocalProvider,
        generation: Long,
        sessionID: String,
        continuationPrefix: String?,
        freshConnection: Boolean,
    ): Reply = withContext(Dispatchers.IO) {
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
        val sessionMsgs = sessions.firstOrNull { it.id == sessionID }?.messages.orEmpty()
        val inputItems = sessionMsgs.map { msg ->
            when (msg.role) {
                LocalMessage.Role.User -> {
                    val content = mutableListOf<JsonValue>(
                        JsonValue.obj("type" to JsonValue.of("input_text"), "text" to JsonValue.of(msg.wireText)),
                    )
                    for (img in msg.allWireImages) {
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
        }.toMutableList()
        if (!continuationPrefix.isNullOrEmpty()) {
            inputItems += JsonValue.obj(
                "role" to JsonValue.of("assistant"),
                "content" to JsonValue.Arr(listOf(JsonValue.obj("type" to JsonValue.of("output_text"), "text" to JsonValue.of(continuationPrefix)))),
            )
            inputItems += JsonValue.obj(
                "role" to JsonValue.of("user"),
                "content" to JsonValue.Arr(listOf(JsonValue.obj("type" to JsonValue.of("input_text"), "text" to JsonValue.of(continuationInstruction(continuationPrefix))))),
            )
        }

        val payloadMap = linkedMapOf<String, JsonValue>(
            "model" to JsonValue.of(active.model),
            "instructions" to JsonValue.of(systemPromptText()),
            "input" to JsonValue.Arr(inputItems),
            "tools" to JsonValue.Arr(responsesTools),
            "store" to JsonValue.of(false),
            "stream" to JsonValue.of(true),
        )
        val effort = effectiveReasoningEffort(active)
        if (effort.isNotEmpty()) {
            payloadMap["reasoning"] = JsonValue.obj("effort" to JsonValue.of(effort))
        }
        val tier = active.serviceTier.trim()
        if (tier.isNotEmpty()) {
            payloadMap["service_tier"] = JsonValue.of(tier)
        }
        val payloadBytes = CanonicalJson.encodeBytes(JsonValue.Obj(payloadMap))
        val reqBuilder = Request.Builder()
            .url(url)
            .post(payloadBytes.toRequestBody("application/json".toMediaType()))
            .header("Authorization", "Bearer ${active.apiKey}")
            .header("Content-Type", "application/json")
            .header("Accept", "text/event-stream")
            .header("Cache-Control", "no-cache")
            .header("originator", "miao")
            .header("User-Agent", "miao/android")
        if (active.oauthAccountID.isNotBlank()) {
            reqBuilder.header("ChatGPT-Account-Id", active.oauthAccountID)
        }
        val http = if (freshConnection) freshStreamingClient() else streamingClient
        val activeCall = http.newCall(reqBuilder.build())
        withContext(Dispatchers.Main.immediate) {
            if (!isGenerationActive(sessionID, generation)) {
                activeCall.cancel()
                throw CancellationException()
            }
            sessionCalls[sessionID] = activeCall
        }

        val textBuf = StringBuilder()
        var lastFlushMs = 0L
        var sawAnyDelta = false
        var truncatedByLength = false
        val callOrder = mutableListOf<String>()
        val callsByItemID = linkedMapOf<String, MutableToolBuilder>()

        suspend fun flushLive(force: Boolean) {
            val now = System.currentTimeMillis()
            if (!force && now - lastFlushMs < STREAM_FLUSH_MS) return
            lastFlushMs = now
            val chunk = textBuf.toString()
            val display = if (continuationPrefix != null) mergeContinuation(continuationPrefix, chunk) else chunk
            withContext(Dispatchers.Main.immediate) {
                if (isGenerationActive(sessionID, generation)) {
                    streamingTexts = streamingTexts + (sessionID to display)
                }
            }
        }

        try {
            activeCall.execute().use { response ->
                if (!response.isSuccessful) {
                    val preview = response.body?.bytes()?.take(400)?.toByteArray()?.toString(Charsets.UTF_8) ?: ""
                    val retryable = response.code == 429 || response.code == 408 || response.code >= 500
                    throw LocalAgentException(
                        context.getString(R.string.local_error_provider_status, response.code, preview),
                        retryable = retryable,
                        statusCode = response.code,
                    )
                }
                val source = response.body?.source()
                    ?: throw LocalAgentException(context.getString(R.string.local_error_unparseable_response))
                while (!source.exhausted()) {
                    if (!isGenerationActive(sessionID, generation)) break
                    val line = source.readUtf8Line() ?: break
                    if (!line.startsWith("data:")) continue
                    val payload = line.substring(5).trim()
                    if (payload == "[DONE]") break
                    if (payload.isEmpty()) continue
                    val event = runCatching { CanonicalJson.parse(payload) }.getOrNull() ?: continue
                    when (event["type"]?.string) {
                        "response.output_text.delta" -> {
                            val delta = event["delta"]?.string
                            if (!delta.isNullOrEmpty()) {
                                textBuf.append(delta)
                                val firstToken = !sawAnyDelta
                                sawAnyDelta = true
                                flushLive(force = firstToken)
                            }
                        }
                        "response.completed" -> break
                        "response.incomplete" -> {
                            val reason = event["response"]?.get("incomplete_details")?.get("reason")?.string
                            if (reason == "max_output_tokens") truncatedByLength = true
                            break
                        }
                        "response.failed" -> {
                            val msg = event["response"]?.get("error")?.get("message")?.string ?: "模型响应中断"
                            throw LocalAgentException(msg, retryable = true)
                        }
                        "error" -> {
                            val msg = event["error"]?.get("message")?.string ?: event["message"]?.string ?: "模型返回错误"
                            throw LocalAgentException(msg, retryable = true)
                        }
                        "response.in_progress", "response.reasoning_summary_text.delta", "response.reasoning_text.delta" -> {
                            if (!sawAnyDelta) {
                                withContext(Dispatchers.Main.immediate) {
                                    if (isGenerationActive(sessionID, generation)) {
                                        sessionTransientStatuses = sessionTransientStatuses + (sessionID to "正在深度思考…")
                                    }
                                }
                            }
                        }
                        "response.output_item.added", "response.output_item.done" -> {
                            val item = event["item"] ?: continue
                            val itemType = item["type"]?.string
                            if (itemType == "reasoning" && !sawAnyDelta) {
                                withContext(Dispatchers.Main.immediate) {
                                    if (isGenerationActive(sessionID, generation)) {
                                        sessionTransientStatuses = sessionTransientStatuses + (sessionID to "正在深度思考…")
                                    }
                                }
                            } else if (itemType == "function_call") {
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
            if (textBuf.isNotEmpty()) {
                runCatching { flushLive(force = true) }
            }
            withContext(Dispatchers.Main.immediate) {
                if (sessionCalls[sessionID] === activeCall) sessionCalls.remove(sessionID)
            }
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
        Reply(text = textBuf.toString(), tools = tools, truncatedByLength = truncatedByLength)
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
            "with fetch_url, inspect and manage workspace files with list_files, read_file (supports UTF-8 text/code " +
            "as well as PDF, DOCX, PPTX, and XLSX), write_file, rename_file, delete_file, and create_zip, generate " +
            "real binary Office and PDF files directly on the phone with create_pptx (.pptx PowerPoint slides), " +
            "create_docx (.docx Word documents), create_xlsx (.xlsx Excel spreadsheets), and create_pdf (.pdf from " +
            "Markdown text AND/OR images such as user-uploaded photos), manipulate PDFs with merge_pdf, split_pdf, " +
            "and pdf_to_images, and call ask_question when you want the user to pick among options or clarify " +
            "requirements via an interactive popup card. " +
            "The user may attach multiple images (also saved in full resolution under `uploads/`), videos (provided " +
            "as sampled keyframes plus saved files under `uploads/`), and documents/files (whose extracted text is " +
            "inline, scanned PDF pages are rendered as images, and original copies live under `uploads/`). " +
            "Paths are relative to the workspace (for example `slides.pptx`, `report.docx`, `budget.xlsx`, `summary.pdf`, or `hello.md`). " +
            "You can also create visual images with two native tools: `generate_image` (calls the active provider's " +
            "`/images/generations` AI image model when supported) and `render_image` (renders rich SVG or HTML/CSS markup " +
            "natively on the phone into a crisp PNG image that appears inline in the chat and syncs across devices). " +
            "Whenever the user asks you to draw/generate an image, illustration, icon, poster, card, diagram, or chart: " +
            "prefer `render_image` directly for vector art, diagrams, cards, posters, charts, and stylized illustrations " +
            "(or fall back to `render_image` if `generate_image` reports the current provider does not support `/images/generations`). " +
            "NEVER just write raw `.svg` text without rendering when the user asks for an image — use `render_image` so they see a real PNG picture inline! " +
            "Whenever the user asks to convert photos to PDF, merge/split/export PDFs, package files into ZIP, or " +
            "create PPT / Word / Excel / PDF files, ALWAYS call the corresponding native tool directly (NEVER write " +
            "Python scripts to generate files) so the app immediately shows a native preview and download card below your reply. " +
            "Be concise. When you create or change a file, say which file you created or changed."
    }

    private fun wireMessages(sessionID: String, continuationPrefix: String? = null): List<JsonValue> {
        val sessionMsgs = sessions.firstOrNull { it.id == sessionID }?.messages.orEmpty()
        val wire = mutableListOf<JsonValue>(
            JsonValue.obj("role" to JsonValue.of("system"), "content" to JsonValue.of(systemPromptText())),
        )
        for (message in sessionMsgs) {
            when (message.role) {
                LocalMessage.Role.User -> {
                    val imgs = message.allWireImages
                    if (imgs.isEmpty()) {
                        wire += JsonValue.obj("role" to JsonValue.of("user"), "content" to JsonValue.of(message.wireText))
                    } else {
                        val parts = mutableListOf<JsonValue>(
                            JsonValue.obj("type" to JsonValue.of("text"), "text" to JsonValue.of(message.wireText)),
                        )
                        for (image in imgs) {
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
        if (!continuationPrefix.isNullOrEmpty()) {
            wire += JsonValue.obj("role" to JsonValue.of("assistant"), "content" to JsonValue.of(continuationPrefix))
            wire += JsonValue.obj("role" to JsonValue.of("user"), "content" to JsonValue.of(continuationInstruction(continuationPrefix)))
        }
        return wire
    }

    private fun toolDefinitions(): List<JsonValue> = builtinToolDefinitions() + mcpTools.map { definition ->
        JsonValue.obj(
            "type" to JsonValue.of("function"),
            "function" to JsonValue.obj(
                "name" to JsonValue.of(definition.name),
                "description" to JsonValue.of(definition.description),
                "parameters" to definition.inputSchema,
            ),
        )
    }




    private suspend fun allowed(sessionID: String, call: ToolCall): Boolean {
        if (autoAllowTools) return true
        if (call.name == "list_files" || call.name == "read_file" || call.name == "ask_question") return true
        val deferred = CompletableDeferred<Boolean>()
        sessionDecisions[sessionID] = deferred
        sessionApprovals = sessionApprovals + (sessionID to LocalApproval(call.name, call.arguments))
        return deferred.await()
    }

    private suspend fun perform(sessionID: String, call: ToolCall) {
        updateMessages(sessionID, markUserInput = false) {
            it.add(LocalMessage(role = LocalMessage.Role.Tool, text = context.getString(R.string.local_tool_calling, call.name), toolName = call.name, createdAtMs = System.currentTimeMillis()))
        }
        persist()
        val arguments = try {
            CanonicalJson.parse(call.arguments).objectMap ?: emptyMap()
        } catch (_: JsonParseException) {
            emptyMap()
        }
        val result = try {
            if (!allowed(sessionID, call)) {
                context.getString(R.string.local_tool_denied)
            } else if (mcpTools.any { it.name == call.name }) {
                callMcp(call)
            } else {
                when (call.name) {
                    "list_files" -> list(arguments["path"]?.string ?: ".")
                    "read_file" -> read(arguments["path"]?.string ?: "")
                    "write_file" -> write(sessionID, arguments["path"]?.string ?: "", arguments["content"]?.string ?: "")
                    "rename_file" -> renameFile(sessionID, arguments["from"]?.string ?: "", arguments["to"]?.string ?: "")
                    "delete_file" -> deleteFile(arguments["path"]?.string ?: "")
                    "create_pptx" -> createPptx(sessionID, arguments)
                    "create_docx" -> createDocx(sessionID, arguments)
                    "create_xlsx" -> createXlsx(sessionID, arguments)
                    "create_pdf" -> createPdf(sessionID, arguments)
                    "merge_pdf" -> mergePdf(sessionID, arguments)
                    "split_pdf" -> splitPdf(sessionID, arguments)
                    "pdf_to_images" -> pdfToImages(sessionID, arguments)
                    "create_zip" -> createZip(sessionID, arguments)
                    "generate_image" -> generateImage(sessionID, arguments)
                    "render_image" -> renderImage(sessionID, arguments)
                    "web_search" -> webSearch(arguments["query"]?.string ?: "")
                    "ask_question" -> askUserQuestion(sessionID, JsonValue.Obj(arguments))
                    "fetch_url" -> fetch(arguments["url"]?.string ?: "")
                    else -> context.getString(R.string.local_tool_unknown, call.name)
                }
            }
        } catch (cancel: CancellationException) {
            throw cancel
        } catch (failure: Throwable) {
            context.getString(R.string.local_tool_failed, message(failure))
        }
        updateMessages(sessionID, markUserInput = false) {
            it.add(LocalMessage(role = LocalMessage.Role.Tool, text = result, toolName = call.name, createdAtMs = System.currentTimeMillis()))
        }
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

    private fun recordWrittenFile(sessionID: String, rel: String) {
        if (rel.isEmpty()) return
        val bucket = sessionWrittenFiles.getOrPut(sessionID) { mutableListOf() }
        if (rel !in bucket) bucket += rel
        fileSyncRevision += 1
    }

    private fun recordGeneratedImage(sessionID: String, base64: String) {
        if (base64.isBlank()) return
        val bucket = sessionGeneratedImages.getOrPut(sessionID) { mutableListOf() }
        if (bucket.size < 4 && base64 !in bucket) bucket += base64
    }

    private fun writeBinaryFile(
        sessionID: String,
        rawPath: String,
        requiredExt: String,
        bytes: ByteArray,
        avoidOverwrite: Boolean = false,
    ): Pair<File, String> {
        val cleaned = rawPath.trim().ifEmpty { "output.$requiredExt" }
        val extLower = requiredExt.lowercase(Locale.ROOT)
        val basePath = if (cleaned.lowercase(Locale.ROOT).endsWith(".$extLower")) cleaned else "$cleaned.$extLower"
        var file = resolve(basePath)
        if (avoidOverwrite && file.exists()) {
            val parentRel = basePath.substringBeforeLast('/', missingDelimiterValue = "")
            val fileName = basePath.substringAfterLast('/')
            val stem = fileName.substringBeforeLast('.', missingDelimiterValue = fileName)
            var allocated: File? = null
            for (suffix in 2..999) {
                val candidateName = "${stem}_$suffix.$extLower"
                val candidateRel = if (parentRel.isEmpty()) candidateName else "$parentRel/$candidateName"
                val candidate = resolve(candidateRel)
                if (!candidate.exists()) {
                    allocated = candidate
                    break
                }
            }
            file = allocated ?: run {
                val fallbackName = "${stem}_${System.currentTimeMillis().toString(36)}.$extLower"
                val fallbackRel = if (parentRel.isEmpty()) fallbackName else "$parentRel/$fallbackName"
                resolve(fallbackRel)
            }
        }
        file.parentFile?.mkdirs()
        writeAtomic(file, bytes)
        val rel = relativePathOf(file)
        recordWrittenFile(sessionID, rel)
        return file to rel
    }

    private suspend fun renderImage(sessionID: String, args: Map<String, JsonValue>): String {
        val rawPath = args["path"]?.string?.trim().orEmpty().ifEmpty { "image.png" }
        val svg = args["svg"]?.string
        val html = args["html"]?.string
        val width = (args["width"]?.long?.toInt() ?: 1024).coerceIn(256, 2048)
        val height = (args["height"]?.long?.toInt() ?: 1024).coerceIn(256, 2048)
        val background = args["background"]?.string?.trim().orEmpty().ifEmpty { "#FFFFFF" }
        val pngBytes = LocalImageRenderer.renderToPng(
            context = context,
            svg = svg,
            html = html,
            width = width,
            height = height,
            background = background,
        )
        val (file, rel) = writeBinaryFile(sessionID, rawPath, "png", pngBytes, avoidOverwrite = true)
        val previewB64 = withContext(Dispatchers.IO) {
            LocalImageRenderer.encodeInlinePreviewBase64(pngBytes, maxEdge = 1024, quality = 85)
        }
        if (!previewB64.isNullOrBlank()) {
            recordGeneratedImage(sessionID, previewB64)
        }
        return "已生成 $rel（${file.length()} 字节，${width}×${height} PNG）"
    }

    private suspend fun generateImage(sessionID: String, args: Map<String, JsonValue>): String {
        val prompt = args["prompt"]?.string?.trim().orEmpty()
        if (prompt.isEmpty()) throw LocalAgentException("请提供要生成的图片描述（prompt）")
        val rawPath = args["path"]?.string?.trim().orEmpty().ifEmpty { "generated_image.png" }
        val size = args["size"]?.string?.trim().orEmpty().ifEmpty { "1024x1024" }
        val explicitModel = args["model"]?.string?.trim().orEmpty()

        var active = provider
        if (active.authKind == LocalProvider.AuthKind.OpenaiOAuth) {
            active = ensureFreshOpenAIToken(active.id, force = false)
        }
        val apiKey = active.apiKey.trim()
        if (apiKey.isEmpty()) {
            return "当前未配置模型 API Key，无法调用生图接口。如果是插画、图标、流程图或海报，请改用 render_image 工具生成 PNG 图片。"
        }

        val base = active.baseURL.trim().trimEnd('/')
            .removeSuffix("/chat/completions")
            .removeSuffix("/responses")
            .removeSuffix("/messages")
        if (base.isEmpty()) {
            return "当前模型服务商未配置接口地址。请改用 render_image 工具绘制 SVG/HTML 并渲染为 PNG 图片。"
        }
        val imageEndpoint = "$base/images/generations"

        val bodyFields = linkedMapOf<String, JsonValue>(
            "prompt" to JsonValue.of(prompt),
            "size" to JsonValue.of(size),
            "n" to JsonValue.of(1L),
            "response_format" to JsonValue.of("b64_json"),
        )
        val chosenModel = explicitModel.ifEmpty {
            val lower = active.model.lowercase(Locale.ROOT)
            if (listOf("image", "dall-e", "seedream", "flux", "imagen", "cogview", "wanx", "kolors").any { it in lower }) {
                active.model
            } else {
                ""
            }
        }
        if (chosenModel.isNotEmpty()) {
            bodyFields["model"] = JsonValue.of(chosenModel)
        }

        val reqBody = CanonicalJson.encodeBytes(JsonValue.Obj(bodyFields))
            .toRequestBody("application/json; charset=utf-8".toMediaType())
        val req = Request.Builder()
            .url(imageEndpoint)
            .header("Authorization", "Bearer $apiKey")
            .header("Accept", "application/json")
            .post(reqBody)
            .build()

        val imageBytes: ByteArray = withContext(Dispatchers.IO) {
            val client = webToolClient.newBuilder()
                .readTimeout(90, TimeUnit.SECONDS)
                .callTimeout(105, TimeUnit.SECONDS)
                .build()
            client.newCall(req).execute().use { resp ->
                val raw = resp.body?.string().orEmpty()
                if (!resp.isSuccessful) {
                    val snippet = raw.take(240).replace('\n', ' ')
                    throw LocalAgentException(
                        "当前模型服务商暂不支持 /images/generations 文生图接口（HTTP ${resp.code}${if (snippet.isNotBlank()) ": $snippet" else ""}）。" +
                            "如果是插画、图标、流程图、海报、信息图或卡片，请立刻改用 render_image 工具用精美 SVG/HTML 渲染高清 PNG 展示给用户；" +
                            "如果是写实照片，请如实告知用户当前模型暂不支持 AI 写实生图，并提示可在设置中配置支持生图的模型。",
                    )
                }
                val parsed = runCatching { CanonicalJson.parse(raw) }.getOrNull()
                val item = parsed?.get("data")?.array?.firstOrNull()
                val b64 = item?.get("b64_json")?.string
                if (!b64.isNullOrBlank()) {
                    LocalImageRenderer.decodeBase64OrNull(b64)
                        ?: throw LocalAgentException("图片数据解码失败")
                } else {
                    val url = item?.get("url")?.string?.trim().orEmpty()
                    if (url.isEmpty()) throw LocalAgentException("生图接口未返回图片数据")
                    val imgReq = Request.Builder().url(url).get().build()
                    client.newCall(imgReq).execute().use { dl ->
                        if (!dl.isSuccessful) throw LocalAgentException("下载生成图片失败（HTTP ${dl.code}）")
                        dl.body?.bytes() ?: throw LocalAgentException("生成图片内容为空")
                    }
                }
            }
        }

        val ext = if (imageBytes.size >= 3 && imageBytes[0] == 0xFF.toByte() && imageBytes[1] == 0xD8.toByte()) "jpg" else "png"
        val (file, rel) = writeBinaryFile(sessionID, rawPath, ext, imageBytes, avoidOverwrite = true)
        val previewB64 = withContext(Dispatchers.IO) {
            LocalImageRenderer.encodeInlinePreviewBase64(imageBytes, maxEdge = 1024, quality = 85)
        }
        if (!previewB64.isNullOrBlank()) {
            recordGeneratedImage(sessionID, previewB64)
        }
        return "已生成 $rel（${file.length()} 字节）"
    }

    private fun createPptx(sessionID: String, args: Map<String, JsonValue>): String {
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
        val (file, rel) = writeBinaryFile(sessionID, rawPath, "pptx", bytes)
        return "已生成 $rel（${file.length()} 字节，共 ${slides.size.coerceAtLeast(1)} 页）"
    }

    private fun createDocx(sessionID: String, args: Map<String, JsonValue>): String {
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
        val (file, rel) = writeBinaryFile(sessionID, rawPath, "docx", bytes)
        return "已生成 $rel（${file.length()} 字节）"
    }

    private fun createXlsx(sessionID: String, args: Map<String, JsonValue>): String {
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
        val (file, rel) = writeBinaryFile(sessionID, rawPath, "xlsx", bytes)
        return "已生成 $rel（${file.length()} 字节，共 ${sheets.size} 个工作表）"
    }

    private fun resolveExistingFile(rawPath: String): File {
        val exact = resolve(rawPath)
        if (exact.isFile) return exact
        val needle = rawPath.replace('\\', '/').substringAfterLast('/').trim()
        if (needle.isEmpty()) return exact
        val uploadsDir = File(workspace, "uploads")
        val entries = uploadsDir.listFiles()?.filter { it.isFile }.orEmpty()
        val match = entries
            .filter { f ->
                f.name == needle ||
                    f.name.endsWith("-$needle") ||
                    f.name.startsWith("${needle.substringBeforeLast('.', needle)}_")
            }
            .maxByOrNull { it.lastModified() }
        return match ?: exact
    }

    private fun recentAttachedImageFiles(sessionID: String): List<File> {
        val session = sessions.firstOrNull { it.id == sessionID } ?: return emptyList()
        val recentUser = session.messages.lastOrNull {
            it.role == LocalMessage.Role.User && (it.images.isNotEmpty() || it.attachmentContext?.contains("原图工作区路径：") == true)
        } ?: return emptyList()

        val fromPaths = mutableListOf<File>()
        recentUser.attachmentContext?.let { ctx ->
            Regex("原图工作区路径：([^）\\n]+)").findAll(ctx).forEach { m ->
                val rel = m.groupValues[1].trim()
                val f = runCatching { resolveExistingFile(rel) }.getOrNull()
                if (f != null && f.isFile) fromPaths += f
            }
        }
        if (fromPaths.isNotEmpty()) return fromPaths

        // Fallback for older sessions whose images were stored only as base64 in message.images
        val uploadsDir = File(workspace, "uploads").apply { mkdirs() }
        return recentUser.images.mapIndexedNotNull { idx, b64 ->
            val bytes = LocalImageRenderer.decodeBase64OrNull(b64) ?: return@mapIndexedNotNull null
            val tmp = File(uploadsDir, "attached_${recentUser.id.take(8)}_${idx + 1}.jpg")
            if (!tmp.isFile) runCatching { writeAtomic(tmp, bytes) }
            tmp.takeIf { it.isFile }
        }
    }

    private fun createPdf(sessionID: String, args: Map<String, JsonValue>): String {
        val rawPath = args["path"]?.string ?: "document.pdf"
        val title = args["title"]?.string
        val content = args["content"]?.string.orEmpty()
        val pageSize = args["page_size"]?.string ?: "a4"
        val explicitImages = (args["images"]?.array ?: emptyList()).mapNotNull { it.string?.trim()?.takeIf(String::isNotEmpty) }
        val useAttached = args["use_attached_images"]?.bool == true || (content.isBlank() && explicitImages.isEmpty())
        val imageFiles = mutableListOf<File>()
        for (p in explicitImages) {
            val f = resolveExistingFile(p)
            if (f.isFile) imageFiles += f
        }
        if (useAttached && imageFiles.isEmpty()) {
            imageFiles += recentAttachedImageFiles(sessionID)
        }
        val bytes = LocalDocumentBuilder.buildPdf(
            title = title,
            content = content,
            imageFiles = imageFiles,
            pageSize = pageSize,
        )
        val (file, rel) = writeBinaryFile(sessionID, rawPath, "pdf", bytes)
        val imgNote = if (imageFiles.isNotEmpty()) "，包含 ${imageFiles.size} 张图片" else ""
        return "已生成 $rel（${file.length()} 字节$imgNote）"
    }

    private fun mergePdf(sessionID: String, args: Map<String, JsonValue>): String {
        val rawInputs = (args["inputs"]?.array ?: emptyList()).mapNotNull { it.string?.trim()?.takeIf(String::isNotEmpty) }
        if (rawInputs.size < 2) throw LocalAgentException("请提供至少 2 个 PDF 文件路径进行合并")
        val inputFiles = rawInputs.map { p ->
            val f = resolveExistingFile(p)
            if (!f.isFile) throw LocalAgentException("找不到 PDF 文件：$p")
            f
        }
        val rawPath = args["path"]?.string ?: "merged.pdf"
        val (bytes, totalPages) = LocalDocumentBuilder.mergePdfs(inputFiles)
        val (file, rel) = writeBinaryFile(sessionID, rawPath, "pdf", bytes)
        return "已合并 ${inputFiles.size} 个 PDF 为 $rel（共 $totalPages 页，${file.length()} 字节）"
    }

    private fun splitPdf(sessionID: String, args: Map<String, JsonValue>): String {
        val rawInput = args["input"]?.string?.trim().orEmpty()
        if (rawInput.isEmpty()) throw LocalAgentException("请提供源 PDF 文件路径")
        val inputFile = resolveExistingFile(rawInput)
        if (!inputFile.isFile) throw LocalAgentException("找不到 PDF 文件：$rawInput")
        val pagesSpec = args["pages"]?.string?.trim().orEmpty()
        if (pagesSpec.isEmpty()) throw LocalAgentException("请提供要提取的页码范围，例如 '1-3,5'")
        val rawPath = args["path"]?.string ?: "split.pdf"
        val (bytes, extracted) = LocalDocumentBuilder.splitPdf(inputFile, pagesSpec)
        val (file, rel) = writeBinaryFile(sessionID, rawPath, "pdf", bytes)
        return "已提取第 ${extracted.joinToString(",")} 页生成 $rel（共 ${extracted.size} 页，${file.length()} 字节）"
    }

    private fun pdfToImages(sessionID: String, args: Map<String, JsonValue>): String {
        val rawInput = args["input"]?.string?.trim().orEmpty()
        if (rawInput.isEmpty()) throw LocalAgentException("请提供源 PDF 文件路径")
        val inputFile = resolveExistingFile(rawInput)
        if (!inputFile.isFile) throw LocalAgentException("找不到 PDF 文件：$rawInput")
        val pagesSpec = args["pages"]?.string?.trim()?.takeIf { it.isNotEmpty() }
        val format = args["format"]?.string?.trim().orEmpty().ifEmpty { "jpg" }
        val rawPrefix = args["output_prefix"]?.string?.trim().orEmpty()
            .ifEmpty { inputFile.nameWithoutExtension.ifEmpty { "pdf" } }
            .replace(Regex("[/\\\\:*?\"<>|\\s]+"), "_")
        val outDir = resolve("pdf_pages")
        val files = LocalDocumentBuilder.renderPdfToImages(
            inputFile = inputFile,
            pagesSpec = pagesSpec,
            format = format,
            outputDir = outDir,
            prefix = rawPrefix,
        )
        if (files.isEmpty()) throw LocalAgentException("未能从该 PDF 导出任何页面图片")
        val relPaths = files.map { f ->
            val rel = relativePathOf(f)
            recordWrittenFile(sessionID, rel)
            rel
        }
        return "已将 PDF 导出为 ${relPaths.size} 张图片：\n" + relPaths.joinToString("\n")
    }

    private fun renameFile(sessionID: String, from: String, to: String): String {
        val src = resolveExistingFile(from)
        if (!src.isFile) throw LocalAgentException("找不到源文件：$from")
        val fromRel = relativePathOf(src)
        val dst = resolve(to)
        if (src.canonicalFile == dst.canonicalFile) {
            return "文件路径未变化：$fromRel"
        }
        dst.parentFile?.mkdirs()
        if (dst.exists()) dst.delete()
        if (!src.renameTo(dst)) {
            src.copyTo(dst, overwrite = true)
            src.delete()
        }
        val rel = relativePathOf(dst)
        recordWrittenFile(sessionID, rel)
        return "已将 $fromRel 重命名为 $rel"
    }

    private fun deleteFile(path: String): String {
        val target = resolve(path)
        if (!target.exists()) throw LocalAgentException("找不到文件：$path")
        if (target.canonicalFile == workspace.canonicalFile) throw LocalAgentException("不能删除工作区根目录")
        val rel = relativePathOf(target)
        val ok = if (target.isDirectory) target.deleteRecursively() else target.delete()
        if (!ok) throw LocalAgentException("删除失败：$rel")
        return "已删除 $rel"
    }

    private fun createZip(sessionID: String, args: Map<String, JsonValue>): String {
        val rawFiles = (args["files"]?.array ?: emptyList()).mapNotNull { it.string?.trim()?.takeIf(String::isNotEmpty) }
        if (rawFiles.isEmpty()) throw LocalAgentException("请提供至少一个要打包的文件路径")
        val resolved = rawFiles.map { p ->
            val f = resolveExistingFile(p)
            if (!f.isFile) throw LocalAgentException("找不到文件：$p")
            f.name to f
        }
        val rawPath = args["path"]?.string ?: "archive.zip"
        val bytes = LocalDocumentBuilder.createZipFromFiles(resolved)
        val (file, rel) = writeBinaryFile(sessionID, rawPath, "zip", bytes)
        return "已打包 ${resolved.size} 个文件为 $rel（${file.length()} 字节）"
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

    fun attachedUserFiles(message: LocalMessage): List<RemoteDownloadedFile> {
        if (message.role != LocalMessage.Role.User || message.files.isEmpty()) return emptyList()
        val seen = LinkedHashSet<String>()
        return message.files.mapNotNull { rel ->
            val f = localDownloadedFile(rel) ?: return@mapNotNull null
            if (!seen.add(f.localFile.absolutePath)) null else f
        }
    }

    private fun normalizeRelPath(raw: String): String =
        raw.trim().replace('\\', '/').trimStart('/')

    private fun isGeneratedFileOverwritten(normalizedRel: String, message: LocalMessage): Boolean {
        if (normalizedRel.isEmpty()) return false
        val all = messages
        val msgIndex = all.indexOfFirst { it.id == message.id }
        if (msgIndex >= 0 && msgIndex + 1 < all.size) {
            for (idx in (msgIndex + 1) until all.size) {
                val later = all[idx]
                if (later.role == LocalMessage.Role.Assistant &&
                    later.files.any { normalizeRelPath(it) == normalizedRel }
                ) {
                    return true
                }
            }
        }
        val current = currentID?.let { id -> sessions.firstOrNull { it.id == id } }
        if (current != null) {
            for (other in sessions) {
                if (other.id != current.id && other.updated > current.updated) {
                    if (other.messages.any { m ->
                            m.role == LocalMessage.Role.Assistant &&
                                m.files.any { normalizeRelPath(it) == normalizedRel }
                        }
                    ) {
                        return true
                    }
                }
            }
        }
        return false
    }

    fun generatedFiles(message: LocalMessage): List<RemoteDownloadedFile> {
        if (message.role != LocalMessage.Role.Assistant) return emptyList()
        var candidatePaths = message.files
        if (candidatePaths.isEmpty()) {
            val all = messages
            val msgIndex = all.indexOfFirst { it.id == message.id }
            if (msgIndex > 0) {
                candidatePaths = LocalChatSyncEngine.extractLegacyToolFiles(all, msgIndex)
            }
        }
        val seen = LinkedHashSet<String>()
        return candidatePaths.mapNotNull { rel ->
            val norm = normalizeRelPath(rel)
            if (isGeneratedFileOverwritten(norm, message)) return@mapNotNull null
            val f = localDownloadedFile(rel) ?: return@mapNotNull null
            if (!seen.add(f.localFile.absolutePath)) null else f
        }
    }

    private fun list(path: String): String {
        val entries = resolve(path).list()?.sorted() ?: emptyList()
        return entries.ifEmpty { listOf(context.getString(R.string.local_list_empty)) }.joinToString("\n")
    }

    private fun read(path: String): String {
        val file = resolveExistingFile(path)
        if (!file.isFile) throw LocalAgentException(context.getString(R.string.local_error_file_missing))
        val ext = file.extension.lowercase(Locale.ROOT)
        if (ext in setOf("pdf", "docx", "pptx", "xlsx")) {
            val extracted = LocalImages.extractDocumentText(file, maxChars = 48_000)
            if (!extracted.isNullOrBlank()) return extracted
            if (ext == "pdf") {
                val pages = LocalDocumentBuilder.getPdfPageCount(file)
                return "（该 PDF 共 $pages 页，未检测到可提取的文本层，可能为扫描版 PDF；可使用 pdf_to_images 导出页面图片或查看附带的页面渲染图）"
            }
            return "（无法从该 ${ext.uppercase(Locale.ROOT)} 文件提取可读文本）"
        }
        // Safe bounded read compatible with Android API 26+ (avoid Java 11 InputStream.readNBytes which requires API 33+).
        val maxBytes = 200_000
        val out = ByteArrayOutputStream(minOf(file.length().toInt().coerceAtLeast(0), maxBytes))
        file.inputStream().use { input ->
            val buf = ByteArray(8192)
            var remaining = maxBytes
            while (remaining > 0) {
                val n = input.read(buf, 0, minOf(buf.size, remaining))
                if (n <= 0) break
                out.write(buf, 0, n)
                remaining -= n
            }
        }
        val text = String(out.toByteArray(), Charsets.UTF_8)
        return text.ifEmpty { context.getString(R.string.local_file_empty) }
    }

    private fun write(sessionID: String, path: String, content: String): String {
        val file = resolve(path)
        file.parentFile?.mkdirs()
        writeAtomic(file, content.toByteArray(Charsets.UTF_8))
        val rel = relativePathOf(file)
        recordWrittenFile(sessionID, rel)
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

    private suspend fun fetch(value: String): String = withContext(Dispatchers.IO) {
        val uri = java.net.URI(value)
        val scheme = uri.scheme?.lowercase()
        if (scheme != "https" && scheme != "http") throw LocalAgentException(context.getString(R.string.local_error_invalid_endpoint))
        val request = Request.Builder().url(value).get().build()
        webToolClient.newCall(request).execute().use { response ->
            val bytes = response.body?.bytes()?.take(20_000)?.toByteArray() ?: ByteArray(0)
            "HTTP ${response.code}\n${String(bytes, Charsets.UTF_8)}"
        }
    }

    private fun isRetryableFailure(failure: Throwable): Boolean = when (failure) {
        is LocalAgentException -> failure.retryable
        is LocalOAuthException -> failure.retryable
        is SocketTimeoutException, is EOFException, is ConnectException, is UnknownHostException, is IOException -> true
        else -> false
    }

    private fun message(failure: Throwable): String = when (failure) {
        is LocalAgentException -> failure.text
        is LocalOAuthException -> failure.text
        is SocketTimeoutException -> "响应超时，网络或模型响应较慢，请点「继续生成」或「重试」"
        is UnknownHostException -> "无法解析服务商域名，请检查网络连接或代理设置"
        is ConnectException -> "无法连接到服务商服务器，请检查网络后重试"
        is EOFException -> "流式连接意外断开，已保留已生成内容，可点击「继续生成」"
        is IOException -> "网络连接中断（${failure.message ?: "IO 错误"}），请点击「继续生成」或「重试」"
        else -> failure.message ?: context.getString(R.string.local_error_unavailable)
    }

    private fun updateMessages(
        sessionID: String,
        markUserInput: Boolean,
        transform: (MutableList<LocalMessage>) -> Unit,
    ) {
        val session = sessions.firstOrNull { it.id == sessionID } ?: return
        val list = session.messages.toMutableList()
        transform(list)
        replaceMessages(sessionID, list, markUserInput = markUserInput)
    }

    private fun replaceMessages(
        sessionID: String,
        list: MutableList<LocalMessage>,
        markUserInput: Boolean,
    ) {
        val now = System.currentTimeMillis()
        sessions = sessions.map { session ->
            if (session.id != sessionID) return@map session
            val title = session.title.ifEmpty {
                list.firstOrNull { it.role == LocalMessage.Role.User }?.text?.take(30) ?: ""
            }
            session.copy(
                messages = list.toList(),
                title = title,
                updated = now,
                created = session.created ?: session.updated.takeIf { it > 0L } ?: now,
                lastInputAt = if (markUserInput) now else (session.lastInputAt ?: session.updated),
            )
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
        loadSyncMeta()
        val encryptedConfig = runCatching { configBox.load() }.getOrNull()?.let { bytes ->
            runCatching { CanonicalJson.parse(bytes) }.getOrNull()
        }
        val legacyConfig = if (encryptedConfig == null) readJson(configFile) else null
        val config = encryptedConfig ?: legacyConfig
        if (config != null) {
            providers = (config["providers"]?.array ?: emptyList()).map { LocalProvider.fromJson(it) }
            selectedID = config["selected"]?.string
            mcpURL = config["mcp"]?.string
            if (legacyConfig != null) {
                runCatching {
                    storeConfig()
                    configFile.delete()
                }
            }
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
        runCatching {
            configBox.save(bytes)
            if (configFile.isFile) configFile.delete()
        }.onFailure {
            writeAtomic(configFile, bytes)
        }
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

    fun createGroup(name: String): LocalSessionGroup? {
        val clean = name.trim()
        if (clean.isEmpty()) return null
        val group = LocalSessionGroup(name = clean)
        groups = groups + group
        markGroupDirty(group.id)
        saveGroups()
        scheduleChatSync()
        return group
    }

    fun renameGroup(id: String, name: String) {
        val clean = name.trim()
        if (clean.isEmpty()) return
        groups = groups.map { if (it.id == id) it.copy(name = clean) else it }
        markGroupDirty(id)
        saveGroups()
        scheduleChatSync()
    }

    fun deleteGroup(id: String) {
        val now = System.currentTimeMillis()
        groups = groups.filterNot { it.id == id }
        if (draftGroupID == id) draftGroupID = null
        val affected = mutableListOf<String>()
        sessions = sessions.map {
            if (it.groupID == id) {
                affected += it.id
                it.copy(groupID = null, updated = now)
            } else {
                it
            }
        }
        markGroupDeleted(id, now)
        affected.forEach { markSessionDirty(it) }
        saveGroups()
        persist()
        scheduleChatSync()
    }

    fun moveSession(sessionID: String, groupID: String?) {
        val now = System.currentTimeMillis()
        sessions = sessions.map { if (it.id == sessionID) it.copy(groupID = groupID, updated = now) else it }
        markSessionDirty(sessionID)
        persist()
        scheduleChatSync()
    }

    fun bindAccountSync(
        accountKeyProvider: (suspend () -> String?)?,
        transport: (suspend (Long, List<HubChatGroupSync>, List<HubChatSessionSync>) -> HubChatSyncResult?)?,
        fileTransport: ChatFileSyncTransport? = null,
    ) {
        syncAccountKeyProvider = accountKeyProvider
        syncTransport = transport
        syncFileTransport = fileTransport
        if (accountKeyProvider == null || transport == null) {
            syncDebounceJob?.cancel()
            syncDebounceJob = null
            chatSyncError = null
        }
    }

    fun scheduleChatSync(delayMs: Long = 1500L) {
        if (syncAccountKeyProvider == null || syncTransport == null) return
        syncDebounceJob?.cancel()
        syncDebounceJob = scope.launch {
            if (delayMs > 0L) delay(delayMs)
            syncAccountChats(forceFull = false)
        }
    }

    suspend fun syncAccountChats(forceFull: Boolean = false) {
        val keyProvider = syncAccountKeyProvider ?: return
        val transport = syncTransport ?: return
        syncLock.withLock {
            if (chatSyncBusy) return
            chatSyncBusy = true
            chatSyncError = null
            try {
                val accountKey = keyProvider()?.takeIf { it.isNotBlank() } ?: return
                val switchedAccount = syncMeta.accountKey.isNotEmpty() && syncMeta.accountKey != accountKey
                val needsFileSyncMigration = syncMeta.fileSyncVersion < LocalChatSyncEngine.CURRENT_FILE_SYNC_VERSION
                val initialForAccount = forceFull || needsFileSyncMigration || syncMeta.accountKey != accountKey || syncMeta.lastSyncedAt <= 0L
                if (switchedAccount) {
                    syncMeta = syncMeta.copy(accountKey = accountKey, lastSyncedAt = 0L)
                } else if (syncMeta.accountKey.isEmpty()) {
                    syncMeta = syncMeta.copy(accountKey = accountKey)
                }

                val now = System.currentTimeMillis()
                val groupsToPush = buildList {
                    val existingKeys = LinkedHashSet<String>()
                    for (group in groups) {
                        val key = LocalChatSyncEngine.normalizeID(group.id)
                        existingKeys += key
                        if (initialForAccount || key in syncMeta.dirtyGroupIDs) {
                            add(LocalChatSyncEngine.toWireGroup(group, syncMeta.groupUpdatedAt[key] ?: now))
                        }
                    }
                    for ((key, deletedAt) in syncMeta.deletedGroups) {
                        if (key !in existingKeys && (initialForAccount || key in syncMeta.dirtyGroupIDs)) {
                            add(
                                HubChatGroupSync(
                                    id = key,
                                    name = "",
                                    createdAt = deletedAt,
                                    updatedAt = deletedAt,
                                    deletedAt = deletedAt,
                                ),
                            )
                        }
                    }
                }

                val sessionsEligibleToPush = buildList {
                    for (session in sessions) {
                        if (session.messages.isEmpty()) continue
                        val key = LocalChatSyncEngine.normalizeID(session.id)
                        if (session.id in runningSessionIDs) continue
                        if (initialForAccount || key in syncMeta.dirtySessionIDs) {
                            add(session)
                        }
                    }
                }
                val uploadResult = uploadMissingWorkspaceFiles(sessionsEligibleToPush)
                val uploadedFileRefs = uploadResult.first
                val failedUploadPaths = uploadResult.second

                val sessionsToPush = buildList {
                    val existingKeys = LinkedHashSet<String>()
                    for (session in sessions) {
                        if (session.messages.isEmpty()) continue
                        val key = LocalChatSyncEngine.normalizeID(session.id)
                        existingKeys += key
                    }
                    for (session in sessionsEligibleToPush) {
                        add(
                            LocalChatSyncEngine.toWireSession(
                                session = session,
                                fileLoader = { rel -> loadInlineSyncWorkspaceFile(rel) },
                                fileRefResolver = { rel -> uploadedFileRefs[rel] },
                            ),
                        )
                    }
                    for ((key, deletedAt) in syncMeta.deletedSessions) {
                        if (key !in existingKeys && (initialForAccount || key in syncMeta.dirtySessionIDs)) {
                            add(
                                HubChatSessionSync(
                                    id = key,
                                    title = "",
                                    groupId = null,
                                    createdAt = deletedAt,
                                    updatedAt = deletedAt,
                                    deletedAt = deletedAt,
                                    messages = emptyList(),
                                ),
                            )
                        }
                    }
                }

                val since = if (initialForAccount) 0L else maxOf(0L, syncMeta.lastSyncedAt - 2000L)
                val batches = buildSessionBatches(sessionsToPush)
                var mergedAny = false
                val allPendingFileRefs = LinkedHashMap<String, String>(syncMeta.pendingFileRefs)
                for ((idx, batch) in batches.withIndex()) {
                    val isFirst = idx == 0
                    val isLast = idx == batches.lastIndex
                    val response = transport(
                        if (isLast) since else Long.MAX_VALUE / 2,
                        if (isFirst) groupsToPush else emptyList(),
                        batch,
                    ) ?: return
                    val merged = LocalChatSyncEngine.merge(
                        localGroups = groups,
                        localSessions = sessions,
                        meta = syncMeta.copy(accountKey = accountKey),
                        remote = response,
                        activeStreamingIDs = runningSessionIDs,
                        fileWriter = { rel, bytes -> materializeSyncWorkspaceFile(rel, bytes) },
                    )
                    syncMeta = merged.meta
                    if (merged.materializedFiles) {
                        fileSyncRevision += 1
                    }
                    allPendingFileRefs.putAll(merged.pendingFileRefs)
                    if (merged.changed) {
                        mergedAny = true
                        groups = merged.groups
                        sessions = merged.sessions
                        if (currentID != null && sessions.none { it.id == currentID }) {
                            currentID = null
                            draftGroupID = null
                        }
                    }
                }
                if (mergedAny) {
                    saveGroups()
                    persist()
                }
                var remainingPendingFileRefs: Map<String, String> = allPendingFileRefs
                if (allPendingFileRefs.isNotEmpty()) {
                    val (downloadedAny, unfulfilled) = downloadMissingWorkspaceFiles(allPendingFileRefs)
                    remainingPendingFileRefs = unfulfilled
                    if (downloadedAny) {
                        fileSyncRevision += 1
                    }
                }
                // Clear dirty flags only for sessions whose files uploaded cleanly.
                val failedSessionKeys = sessionsEligibleToPush
                    .filter { session ->
                        LocalChatSyncEngine.referencedFiles(session).any { it in failedUploadPaths }
                    }
                    .map { LocalChatSyncEngine.normalizeID(it.id) }
                    .toSet()
                val uploadedGroupKeys = groupsToPush.map { it.id }.toSet()
                val uploadedSessionKeys = sessionsToPush.map { it.id }.toSet() - failedSessionKeys
                syncMeta = syncMeta.copy(
                    dirtyGroupIDs = syncMeta.dirtyGroupIDs - uploadedGroupKeys,
                    dirtySessionIDs = (syncMeta.dirtySessionIDs - uploadedSessionKeys) + failedSessionKeys,
                    fileSyncVersion = LocalChatSyncEngine.CURRENT_FILE_SYNC_VERSION,
                    pendingFileRefs = remainingPendingFileRefs,
                )
                saveSyncMeta()
                chatSyncLastAt = System.currentTimeMillis()
            } catch (failure: Throwable) {
                if (failure !is CancellationException) {
                    chatSyncError = "对话同步暂时不可用，已保存在本机"
                }
            } finally {
                chatSyncBusy = false
            }
        }
    }

    private fun loadInlineSyncWorkspaceFile(rel: String): ByteArray? {
        val safe = LocalChatSyncEngine.normalizeSyncRelativePath(rel) ?: return null
        val file = runCatching { resolve(safe) }.getOrNull() ?: return null
        if (!file.isFile) return null
        val len = file.length()
        if (len <= 0L || len > LocalChatSyncEngine.MAX_INLINE_BLOB_BYTES) return null
        return runCatching { file.readBytes() }.getOrNull()
    }

    private suspend fun uploadMissingWorkspaceFiles(
        sessionsToPush: List<LocalSession>,
    ): Pair<Map<String, String>, Set<String>> {
        val fileTransport = syncFileTransport ?: return emptyMap<String, String>() to emptySet()
        val relPaths = LinkedHashSet<String>()
        for (s in sessionsToPush) {
            relPaths.addAll(LocalChatSyncEngine.referencedFiles(s))
        }
        if (relPaths.isEmpty()) return emptyMap<String, String>() to emptySet()

        data class LocalCandidate(val rel: String, val file: File, val sha256: String, val mime: String)
        val candidates = withContext(Dispatchers.IO) {
            relPaths.mapNotNull { rel ->
                val file = runCatching { resolve(rel) }.getOrNull() ?: return@mapNotNull null
                if (!file.isFile) return@mapNotNull null
                val len = file.length()
                if (len <= 0L || len > LocalChatSyncEngine.MAX_SYNC_FILE_BYTES) return@mapNotNull null
                val bytes = runCatching { file.readBytes() }.getOrNull() ?: return@mapNotNull null
                val sha = LocalChatSyncEngine.sha256Hex(bytes)
                LocalCandidate(rel, file, sha, guessMimeType(file.name))
            }
        }
        if (candidates.isEmpty()) return emptyMap<String, String>() to emptySet()

        val uniqueHashes = candidates.map { it.sha256 }.distinct()
        val alreadyPresent = runCatching { fileTransport.existingFiles(uniqueHashes) }.getOrDefault(emptySet())
        val uploadedHashes = alreadyPresent.toMutableSet()
        for (item in candidates) {
            if (item.sha256 in uploadedHashes) continue
            val bytes = withContext(Dispatchers.IO) { runCatching { item.file.readBytes() }.getOrNull() } ?: continue
            val ok = runCatching {
                fileTransport.uploadFile(item.sha256, item.file.name, item.mime, bytes)
            }.getOrDefault(false)
            if (ok) uploadedHashes += item.sha256
        }
        val refs = LinkedHashMap<String, String>()
        val failedPaths = LinkedHashSet<String>()
        for (item in candidates) {
            if (item.sha256 in uploadedHashes) {
                refs[item.rel] = item.sha256
            } else {
                failedPaths += item.rel
            }
        }
        return refs to failedPaths
    }

    private suspend fun downloadMissingWorkspaceFiles(
        refs: Map<String, String>,
    ): Pair<Boolean, Map<String, String>> {
        val fileTransport = syncFileTransport ?: return false to refs
        val missing = withContext(Dispatchers.IO) {
            refs.entries.filter { (rel, expectedSha) ->
                val target = runCatching { resolve(rel) }.getOrNull() ?: return@filter false
                if (!target.isFile || target.length() <= 0L) return@filter true
                val existingBytes = runCatching { target.readBytes() }.getOrNull() ?: return@filter true
                LocalChatSyncEngine.sha256Hex(existingBytes) != expectedSha
            }
        }
        if (missing.isEmpty()) return false to emptyMap()
        var anyWritten = false
        val remaining = LinkedHashMap<String, String>()
        for ((rel, expectedSha) in missing) {
            val bytes = runCatching { fileTransport.downloadFile(expectedSha) }.getOrNull()
            if (bytes == null || bytes.isEmpty() || bytes.size > LocalChatSyncEngine.MAX_SYNC_FILE_BYTES) {
                remaining[rel] = expectedSha
                continue
            }
            val actualSha = withContext(Dispatchers.IO) { LocalChatSyncEngine.sha256Hex(bytes) }
            if (actualSha != expectedSha) {
                remaining[rel] = expectedSha
                continue
            }
            val written = withContext(Dispatchers.IO) { materializeSyncWorkspaceFile(rel, bytes) }
            if (written) {
                anyWritten = true
            } else {
                val verified = withContext(Dispatchers.IO) {
                    val target = runCatching { resolve(rel) }.getOrNull()
                    target != null && target.isFile &&
                        runCatching { LocalChatSyncEngine.sha256Hex(target.readBytes()) == expectedSha }.getOrDefault(false)
                }
                if (!verified) remaining[rel] = expectedSha
            }
        }
        return anyWritten to remaining
    }

    private fun materializeSyncWorkspaceFile(rel: String, bytes: ByteArray): Boolean {
        val safe = LocalChatSyncEngine.normalizeSyncRelativePath(rel) ?: return false
        if (bytes.isEmpty() || bytes.size > LocalChatSyncEngine.MAX_SYNC_FILE_BYTES) return false
        val target = runCatching { resolve(safe) }.getOrNull() ?: return false
        if (target.isFile && target.length() == bytes.size.toLong()) {
            val existing = runCatching { target.readBytes() }.getOrNull()
            if (existing != null && existing.contentEquals(bytes)) return false
        }
        return runCatching {
            target.parentFile?.mkdirs()
            writeAtomic(target, bytes)
            true
        }.getOrDefault(false)
    }

    private fun buildSessionBatches(items: List<HubChatSessionSync>): List<List<HubChatSessionSync>> {
        if (items.isEmpty()) return listOf(emptyList())
        val batches = mutableListOf<List<HubChatSessionSync>>()
        var current = mutableListOf<HubChatSessionSync>()
        var currentBytes = 0
        for (item in items) {
            val size = CanonicalJson.encodeBytes(item.toJson()).size
            if (current.isNotEmpty() && (current.size >= LocalChatSyncEngine.MAX_BATCH_SESSIONS || currentBytes + size > LocalChatSyncEngine.MAX_BATCH_BYTES)) {
                batches += current
                current = mutableListOf()
                currentBytes = 0
            }
            current += item
            currentBytes += size
        }
        if (current.isNotEmpty()) batches += current
        return batches
    }

    private fun markSessionDirty(id: String) {
        val key = LocalChatSyncEngine.normalizeID(id)
        if (key.isEmpty()) return
        syncMeta = syncMeta.copy(
            deletedSessions = syncMeta.deletedSessions - key,
            dirtySessionIDs = syncMeta.dirtySessionIDs + key,
        )
        saveSyncMeta()
    }

    private fun markSessionDeleted(id: String, at: Long = System.currentTimeMillis()) {
        val key = LocalChatSyncEngine.normalizeID(id)
        if (key.isEmpty()) return
        syncMeta = syncMeta.copy(
            deletedSessions = syncMeta.deletedSessions + (key to at),
            dirtySessionIDs = syncMeta.dirtySessionIDs + key,
        )
        saveSyncMeta()
    }

    private fun markGroupDirty(id: String, at: Long = System.currentTimeMillis()) {
        val key = LocalChatSyncEngine.normalizeID(id)
        if (key.isEmpty()) return
        syncMeta = syncMeta.copy(
            deletedGroups = syncMeta.deletedGroups - key,
            groupUpdatedAt = syncMeta.groupUpdatedAt + (key to at),
            dirtyGroupIDs = syncMeta.dirtyGroupIDs + key,
        )
        saveSyncMeta()
    }

    private fun markGroupDeleted(id: String, at: Long = System.currentTimeMillis()) {
        val key = LocalChatSyncEngine.normalizeID(id)
        if (key.isEmpty()) return
        syncMeta = syncMeta.copy(
            deletedGroups = syncMeta.deletedGroups + (key to at),
            groupUpdatedAt = syncMeta.groupUpdatedAt - key,
            dirtyGroupIDs = syncMeta.dirtyGroupIDs + key,
        )
        saveSyncMeta()
    }

    private fun loadSyncMeta() {
        val parsed = readJson(syncMetaFile) ?: return
        syncMeta = LocalChatSyncMeta.fromJson(parsed)
    }

    private fun saveSyncMeta() {
        runCatching {
            writeAtomic(syncMetaFile, CanonicalJson.encodeBytes(syncMeta.toJson()))
        }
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
        val id = currentID ?: return
        val waiter = sessionQuestionWaiters.remove(id) ?: return
        sessionPendingQuestions = sessionPendingQuestions - id
        if (rejected) {
            waiter.complete("User dismissed the question.")
        } else {
            val formatted = answers.mapIndexed { idx, chosen ->
                "Q${idx + 1}: ${chosen.joinToString(", ")}"
            }.joinToString("\n")
            waiter.complete(formatted.ifEmpty { "No selection" })
        }
    }

    private suspend fun askUserQuestion(sessionID: String, args: JsonValue): String {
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
        sessionQuestionWaiters[sessionID] = deferred
        sessionPendingQuestions = sessionPendingQuestions + (sessionID to parsed)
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
        val html = webToolClient.newCall(request).execute().use { resp ->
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

    companion object {
        internal fun builtinToolDefinitions(): List<JsonValue> = listOf(
            tool("web_search", "Search the web for up-to-date news, facts, and real-time information.", listOf("query")),
            tool("fetch_url", "Fetch an HTTP(S) URL and return its readable text content", listOf("url")),
            tool("list_files", "List files under a workspace directory", listOf("path")),
            tool("read_file", "Read a file from the workspace (supports UTF-8 text/code as well as PDF, DOCX, PPTX, and XLSX documents)", listOf("path")),
            tool("write_file", "Write a UTF-8 text file in the workspace", listOf("path", "content")),
            tool("rename_file", "Rename or move an existing file inside the workspace", listOf("from", "to")),
            tool("delete_file", "Delete a file from the workspace", listOf("path")),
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
                    "description" to JsonValue.of("Create a clean paginated PDF (.pdf) file in the workspace from Markdown text AND/OR images (e.g. combining user-uploaded photos into one PDF)."),
                    "parameters" to JsonValue.obj(
                        "type" to JsonValue.of("object"),
                        "properties" to JsonValue.obj(
                            "path" to JsonValue.obj("type" to JsonValue.of("string"), "description" to JsonValue.of("Output filename ending in .pdf")),
                            "title" to JsonValue.obj("type" to JsonValue.of("string"), "description" to JsonValue.of("Optional document title")),
                            "content" to JsonValue.obj("type" to JsonValue.of("string"), "description" to JsonValue.of("Optional Markdown text content")),
                            "images" to JsonValue.obj(
                                "type" to JsonValue.of("array"),
                                "items" to JsonValue.obj("type" to JsonValue.of("string")),
                                "description" to JsonValue.of("Optional list of workspace image paths (e.g. uploads/photo.jpg) to embed as PDF pages"),
                            ),
                            "use_attached_images" to JsonValue.obj(
                                "type" to JsonValue.of("boolean"),
                                "description" to JsonValue.of("Set true to automatically embed the images attached in the user's message"),
                            ),
                            "page_size" to JsonValue.obj(
                                "type" to JsonValue.of("string"),
                                "description" to JsonValue.of("'a4' (default) or 'fit' (match each image's aspect ratio)"),
                            ),
                        ),
                        "required" to JsonValue.Arr(listOf(JsonValue.of("path"))),
                    ),
                ),
            ),
            JsonValue.obj(
                "type" to JsonValue.of("function"),
                "function" to JsonValue.obj(
                    "name" to JsonValue.of("merge_pdf"),
                    "description" to JsonValue.of("Merge two or more workspace PDF files into a single PDF file."),
                    "parameters" to JsonValue.obj(
                        "type" to JsonValue.of("object"),
                        "properties" to JsonValue.obj(
                            "inputs" to JsonValue.obj(
                                "type" to JsonValue.of("array"),
                                "items" to JsonValue.obj("type" to JsonValue.of("string")),
                                "description" to JsonValue.of("Ordered workspace paths of source PDF files"),
                            ),
                            "path" to JsonValue.obj("type" to JsonValue.of("string"), "description" to JsonValue.of("Output filename ending in .pdf")),
                        ),
                        "required" to JsonValue.Arr(listOf(JsonValue.of("inputs"), JsonValue.of("path"))),
                    ),
                ),
            ),
            JsonValue.obj(
                "type" to JsonValue.of("function"),
                "function" to JsonValue.obj(
                    "name" to JsonValue.of("split_pdf"),
                    "description" to JsonValue.of("Extract specific pages or page ranges (1-based, e.g. '1-3,5,7-9') from a workspace PDF into a new PDF file."),
                    "parameters" to JsonValue.obj(
                        "type" to JsonValue.of("object"),
                        "properties" to JsonValue.obj(
                            "input" to JsonValue.obj("type" to JsonValue.of("string"), "description" to JsonValue.of("Source PDF path in the workspace")),
                            "pages" to JsonValue.obj("type" to JsonValue.of("string"), "description" to JsonValue.of("1-based page specification, e.g. '1-3', '2,4,6-8'")),
                            "path" to JsonValue.obj("type" to JsonValue.of("string"), "description" to JsonValue.of("Output filename ending in .pdf")),
                        ),
                        "required" to JsonValue.Arr(listOf(JsonValue.of("input"), JsonValue.of("pages"), JsonValue.of("path"))),
                    ),
                ),
            ),
            JsonValue.obj(
                "type" to JsonValue.of("function"),
                "function" to JsonValue.obj(
                    "name" to JsonValue.of("pdf_to_images"),
                    "description" to JsonValue.of("Render pages of a workspace PDF into high-resolution JPG or PNG image files."),
                    "parameters" to JsonValue.obj(
                        "type" to JsonValue.of("object"),
                        "properties" to JsonValue.obj(
                            "input" to JsonValue.obj("type" to JsonValue.of("string"), "description" to JsonValue.of("Source PDF path in the workspace")),
                            "pages" to JsonValue.obj("type" to JsonValue.of("string"), "description" to JsonValue.of("Optional 1-based page range, e.g. '1-5' (defaults to all pages, up to 20)")),
                            "output_prefix" to JsonValue.obj("type" to JsonValue.of("string"), "description" to JsonValue.of("Optional filename prefix for output images")),
                            "format" to JsonValue.obj("type" to JsonValue.of("string"), "description" to JsonValue.of("'jpg' (default) or 'png'")),
                        ),
                        "required" to JsonValue.Arr(listOf(JsonValue.of("input"))),
                    ),
                ),
            ),
            JsonValue.obj(
                "type" to JsonValue.of("function"),
                "function" to JsonValue.obj(
                    "name" to JsonValue.of("create_zip"),
                    "description" to JsonValue.of("Package one or more workspace files into a single downloadable .zip archive."),
                    "parameters" to JsonValue.obj(
                        "type" to JsonValue.of("object"),
                        "properties" to JsonValue.obj(
                            "path" to JsonValue.obj("type" to JsonValue.of("string"), "description" to JsonValue.of("Output filename ending in .zip")),
                            "files" to JsonValue.obj(
                                "type" to JsonValue.of("array"),
                                "items" to JsonValue.obj("type" to JsonValue.of("string")),
                                "description" to JsonValue.of("Workspace relative paths of files to include"),
                            ),
                        ),
                        "required" to JsonValue.Arr(listOf(JsonValue.of("path"), JsonValue.of("files"))),
                    ),
                ),
            ),
            JsonValue.obj(
                "type" to JsonValue.of("function"),
                "function" to JsonValue.obj(
                    "name" to JsonValue.of("render_image"),
                    "description" to JsonValue.of("Render rich self-contained SVG or HTML/CSS markup natively into a crisp PNG image in the workspace and display it inline in the chat. Works with any text model for illustrations, diagrams, charts, posters, icons, and cards."),
                    "parameters" to JsonValue.obj(
                        "type" to JsonValue.of("object"),
                        "properties" to JsonValue.obj(
                            "path" to JsonValue.obj("type" to JsonValue.of("string"), "description" to JsonValue.of("Output filename ending in .png, e.g. 'cat.png' or 'poster.png'")),
                            "svg" to JsonValue.obj("type" to JsonValue.of("string"), "description" to JsonValue.of("Complete <svg ...>...</svg> markup with explicit viewBox")),
                            "html" to JsonValue.obj("type" to JsonValue.of("string"), "description" to JsonValue.of("Self-contained HTML/CSS snippet (alternative to svg)")),
                            "width" to JsonValue.obj("type" to JsonValue.of("integer"), "description" to JsonValue.of("Output PNG width in pixels (256-2048, default 1024)")),
                            "height" to JsonValue.obj("type" to JsonValue.of("integer"), "description" to JsonValue.of("Output PNG height in pixels (256-2048, default 1024)")),
                            "background" to JsonValue.obj("type" to JsonValue.of("string"), "description" to JsonValue.of("CSS background color, e.g. '#FFFFFF' or 'transparent'")),
                        ),
                        "required" to JsonValue.Arr(listOf(JsonValue.of("path"))),
                    ),
                ),
            ),
            JsonValue.obj(
                "type" to JsonValue.of("function"),
                "function" to JsonValue.obj(
                    "name" to JsonValue.of("generate_image"),
                    "description" to JsonValue.of("Generate an image via the active provider's OpenAI-compatible /images/generations endpoint, save it to the workspace, and display it inline. If the provider does not support /images/generations, fall back to render_image."),
                    "parameters" to JsonValue.obj(
                        "type" to JsonValue.of("object"),
                        "properties" to JsonValue.obj(
                            "prompt" to JsonValue.obj("type" to JsonValue.of("string"), "description" to JsonValue.of("Detailed description of the image to generate")),
                            "path" to JsonValue.obj("type" to JsonValue.of("string"), "description" to JsonValue.of("Optional output filename ending in .png or .jpg")),
                            "size" to JsonValue.obj("type" to JsonValue.of("string"), "description" to JsonValue.of("Image size, e.g. '1024x1024', '1024x1536', or '1536x1024'")),
                            "model" to JsonValue.obj("type" to JsonValue.of("string"), "description" to JsonValue.of("Optional explicit image generation model ID")),
                        ),
                        "required" to JsonValue.Arr(listOf(JsonValue.of("prompt"))),
                    ),
                ),
            ),
            tool("ask_question", "Ask the user a structured single- or multi-select question.", listOf("question")),
        )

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

        private const val STREAM_FLUSH_MS = 100L
        private const val MAX_PRE_TOKEN_RETRIES = 4
        private const val MAX_AUTO_CONTINUATIONS = 3

        private val streamingClient: OkHttpClient by lazy {
            OkHttpClient.Builder()
                .connectTimeout(30, TimeUnit.SECONDS)
                .readTimeout(600, TimeUnit.SECONDS)
                .writeTimeout(30, TimeUnit.SECONDS)
                .callTimeout(0, TimeUnit.MILLISECONDS)
                .connectionPool(ConnectionPool(4, 25, TimeUnit.SECONDS))
                .retryOnConnectionFailure(true)
                .build()
        }

        private fun freshStreamingClient(): OkHttpClient =
            OkHttpClient.Builder()
                .connectTimeout(30, TimeUnit.SECONDS)
                .readTimeout(600, TimeUnit.SECONDS)
                .writeTimeout(30, TimeUnit.SECONDS)
                .callTimeout(0, TimeUnit.MILLISECONDS)
                .connectionPool(ConnectionPool(0, 1, TimeUnit.SECONDS))
                .retryOnConnectionFailure(true)
                .build()

        private val webToolClient: OkHttpClient by lazy {
            OkHttpClient.Builder()
                .connectTimeout(15, TimeUnit.SECONDS)
                .readTimeout(15, TimeUnit.SECONDS)
                .writeTimeout(15, TimeUnit.SECONDS)
                .build()
        }

        const val MANAGED_MIAO_WALLET_PROVIDER_ID = "miao-cn-wallet"

        fun reasoningEffortLabel(raw: String): String = when (raw.trim().lowercase(Locale.ROOT)) {
            "" -> "默认"
            "none" -> "关闭"
            "enabled" -> "开启"
            "minimal" -> "极低"
            "low" -> "低"
            "medium" -> "中"
            "high" -> "高"
            "xhigh" -> "极高"
            "max" -> "最大"
            else -> raw
        }

        fun serviceTierLabel(raw: String): String = when (raw.trim().lowercase(Locale.ROOT)) {
            "", "default", "auto" -> "标准"
            "priority" -> "快速"
            "ultrafast" -> "极速"
            "flex" -> "弹性"
            else -> raw
        }

        fun continuationInstruction(prefix: String): String {
            val tail = prefix.takeLast(240).trim()
            return "请从刚才中断的位置无缝继续输出，不要重复前面已经写过的内容，也不要额外解释。" +
                if (tail.isNotEmpty()) "\n上文末尾片段：\n$tail" else ""
        }

        fun mergeContinuation(prefix: String, continuation: String): String {
            if (prefix.isEmpty()) return continuation
            if (continuation.isEmpty()) return prefix
            val maxOverlap = minOf(prefix.length, continuation.length, 240)
            for (len in maxOverlap downTo 8) {
                if (prefix.regionMatches(prefix.length - len, continuation, 0, len)) {
                    return prefix + continuation.substring(len)
                }
            }
            return prefix + continuation
        }

        fun buildAttachmentPlaceholder(imageCount: Int, attachments: List<LocalDraftAttachment>): String {
            val nonImageNames = attachments.filter { it.kind != LocalDraftAttachment.Kind.Image }.map { it.name }
            return when {
                nonImageNames.isEmpty() && imageCount == 1 -> "（图片）"
                nonImageNames.isEmpty() && imageCount > 1 -> "（$imageCount 张图片）"
                imageCount == 0 && nonImageNames.size == 1 -> "（附件：${nonImageNames.first()}）"
                else -> "（${imageCount + nonImageNames.size} 个附件）"
            }
        }

        fun isSyntheticAttachmentPlaceholder(text: String): Boolean {
            val trimmed = text.trim()
            return trimmed == "（图片）" ||
                Regex("^（\\d+ 张图片）$").matches(trimmed) ||
                Regex("^（附件：.+）$").matches(trimmed) ||
                Regex("^（\\d+ 个附件）$").matches(trimmed)
        }
    }
}

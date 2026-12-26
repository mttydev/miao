package dev.miao.app

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import dev.miao.core.AuthorizationBlockedException
import dev.miao.core.AuthorizationScope
import dev.miao.core.AuthorizedHost
import dev.miao.core.CanonicalJson
import dev.miao.core.CheckpointStore
import dev.miao.core.ClientScenePhase
import dev.miao.core.ConnectionCoordinator
import dev.miao.core.DeviceIdentity
import dev.miao.core.CommandInspectionResult
import dev.miao.core.HostCapabilities
import dev.miao.core.HubAccount
import dev.miao.core.SessionSelection
import dev.miao.core.HubConnection
import dev.miao.core.JsonValue
import dev.miao.core.OperationKind
import dev.miao.core.OperationStatus
import dev.miao.core.OperationTarget
import dev.miao.core.PendingOperation
import dev.miao.core.ProtocolIncompatibleException
import dev.miao.core.RemoteConnectionState
import dev.miao.core.RemoteMethod
import dev.miao.core.RemotePermission
import dev.miao.core.RemoteRPCException
import dev.miao.core.SessionAddress
import java.io.File
import java.io.RandomAccessFile
import java.net.URI
import java.security.MessageDigest
import java.util.UUID
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicInteger
import java.util.concurrent.atomic.AtomicLong
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Deferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.async
import kotlinx.coroutines.awaitAll
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.Semaphore
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.sync.withPermit
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull
import okhttp3.OkHttpClient
import okhttp3.Request

private const val WORKSPACE_FILE_CACHE_TTL_MS = 5_000L

class HostClient(
    initial: AuthorizedHost,
    private val identity: DeviceIdentity,
    directory: File,
    private val cacheRoot: File,
    private val account: HubAccount?,
    val scope: CoroutineScope,
) {
    var record by mutableStateOf(initial)
        private set
    val store = CheckpointStore(
        directory,
        AuthorizationScope(initial.grant.publicKey, initial.grant.id, initial.host.target.hostID),
    )
    var state by mutableStateOf(RemoteConnectionState.QUIESCENT)
    var capabilities by mutableStateOf(HostCapabilities.LEGACY)
    var projects by mutableStateOf<List<JsonValue>>(emptyList())
    var lists by mutableStateOf<Map<String, List<SessionSummary>>>(emptyMap())
    var next by mutableStateOf<Map<String, String>>(emptyMap())
    var operations by mutableStateOf<List<PendingOperation>>(emptyList())
    var error by mutableStateOf<String?>(null)
    var providers by mutableStateOf<ProviderDirectory?>(null)
    var providersError by mutableStateOf<String?>(null)
    var inbox by mutableStateOf<List<InboxEntry>>(emptyList())
    var inboxError by mutableStateOf<String?>(null)
    var sendingTargets by mutableStateOf<Set<String>>(emptySet())

    val sessions = mutableStateMapOf<String, RemoteSession>()
    private val mutex = Mutex()
    private var connection: HubConnection? = null
    private var runtimeID = initial.host.target.runtimeID
    private var closed = false
    private val writes = AtomicInteger(0)
    private var scene: UUID? = null
    private var observer: Job? = null
    private val coordinator = ConnectionCoordinator(scope = scope, connect = { connect() })
    private data class CachedFileStat(
        val result: RemoteFileProbeResult,
        val cachedAtMs: Long,
    )

    private data class CachedDownloadedFile(
        val file: RemoteDownloadedFile,
        val cachedAtMs: Long,
    )

    private val fileStatCache = ConcurrentHashMap<String, CachedFileStat>()
    private val filePrefetchCache = ConcurrentHashMap<String, CachedDownloadedFile>()
    private val inFlightDownloads = ConcurrentHashMap<String, Deferred<RemoteDownloadedFile>>()
    @Volatile private var lanUnreachableUntilMs: Long = 0L

    init {
        observer = scope.launch {
            coordinator.state.collect { value ->
                state = value
                if (value == RemoteConnectionState.READY) sessions.values.forEach { it.resume() }
                if (value != RemoteConnectionState.READY) sessions.values.forEach { it.pause() }
            }
        }
    }

    val ready: Boolean get() = state == RemoteConnectionState.READY && !record.expired && !closed
    val runtime: String get() = runtimeID

    fun connectionDescription(): String = when {
        record.expired -> "授权已过期，请在电脑上重新配对"
        state == RemoteConnectionState.READY -> "已连接"
        state == RemoteConnectionState.CONNECTING -> "正在连接…"
        state == RemoteConnectionState.SYNCING -> "正在同步会话…"
        state == RemoteConnectionState.AUTHORIZATION_BLOCKED -> "授权需要重新核对"
        state == RemoteConnectionState.PROTOCOL_BLOCKED -> "请更新电脑和 App 的版本"
        state == RemoteConnectionState.OFFLINE -> "离线，回到前台后会重新连接"
        state == RemoteConnectionState.DRAINING -> "正在断开连接…"
        else -> "等待连接"
    }

    fun sending(sessionID: String): Boolean = sendingTargets.contains(sessionID)

    suspend fun scene(id: UUID, phase: ClientScenePhase) = mutex.withLock {
        if (closed) return@withLock
        scene = id
        coordinator.scene(id, phase)
    }

    suspend fun removeScene(id: UUID) = mutex.withLock {
        coordinator.removeScene(id)
    }

    suspend fun close() = mutex.withLock {
        closed = true
        observer?.cancel()
        scene?.let { coordinator.removeScene(it) }
        connection?.close()
        sessions.values.forEach { it.drain() }
        while (writes.get() > 0) delay(20)
        state = RemoteConnectionState.QUIESCENT
    }

    suspend fun request(
        method: RemoteMethod,
        sessionID: String? = null,
        projectID: String? = null,
        operationID: UUID? = null,
        payload: JsonValue = JsonValue.Obj(emptyMap()),
        timeoutMs: Long = 15_000L,
    ): JsonValue {
        val current = connection
        if (!ready || current == null) throw RemoteRPCException.Disconnected()
        return current.request(method, sessionID, projectID, operationID, payload, timeoutMs)
    }

    private fun beginWrite() {
        writes.incrementAndGet()
    }

    private fun endWrite() {
        writes.decrementAndGet()
    }

    private suspend fun connect(): HubConnection {
        val currentRecord = record
        if (currentRecord.accountID != null && account != null) {
            if (account.authenticatedAccountID() != currentRecord.accountID) throw AuthorizationBlockedException()
            val matching = account.cachedOrFreshHosts().filter {
                it.hostID == currentRecord.host.target.hostID
            }
            if (matching.isNotEmpty() && matching.all { it.revokedAt != null }) {
                throw AuthorizationBlockedException()
            }
            val discovered = matching.firstOrNull {
                it.runtimeID == currentRecord.host.target.runtimeID && it.online && it.revokedAt == null
            } ?: matching.firstOrNull {
                it.online && it.revokedAt == null
            } ?: throw RemoteRPCException.Disconnected()
            val admitted = HubConnection.autoAdmit(
                account = account,
                discovered = discovered,
                identity = identity.loadOrCreate(),
                accountAccess = true,
                existingID = currentRecord.id,
                persist = { _, _ -> },
                reconcile = { synchronize(it) },
            )
            if (closed) {
                admitted.connection.close()
                throw RemoteRPCException.Disconnected()
            }
            record = AuthorizedHost(admitted.host, admitted.grant, currentRecord.accountID)
            runtimeID = admitted.connection.target.runtimeID
            sessions.values.forEach { it.updateRuntime(runtimeID) }
            connection = admitted.connection
            return admitted.connection
        }
        if (currentRecord.expired || closed) throw AuthorizationBlockedException()
        val currentAccount = account
        val opened = HubConnection.open(
            host = currentRecord.host,
            identity = identity.loadOrCreate(),
            // A paired host has no accountID of its own, but the relay socket still
            // requires the signed-in account's bearer credential.
            authorize = currentAccount?.let { acct ->
                suspend {
                    acct.relayAuthorization(
                        currentRecord.host.hubURL,
                        currentRecord.host.target.hostID,
                        currentRecord.host.target.runtimeID,
                    )
                }
            },
            reconcile = { synchronize(it) },
        )
        if (closed) {
            opened.close()
            throw RemoteRPCException.Disconnected()
        }
        runtimeID = opened.target.runtimeID
        sessions.values.forEach { it.updateRuntime(runtimeID) }
        connection = opened
        return opened
    }

    private suspend fun synchronize(connection: HubConnection) {
        if (closed) throw CancellationException()
        capabilities = connection.capabilities
        writes.incrementAndGet()
        try {
            // Query uncertain operations with their original IDs and payloads. Never resend them here.
            for (operation in store.reconciliation()) {
                try {
                    val result = connection.request(
                        RemoteMethod.OperationGet,
                        sessionID = operation.target.sessionID,
                        projectID = operation.target.projectID,
                        payload = JsonValue.obj("operationID" to JsonValue.of(operation.id.toString().lowercase())),
                    )
                    if (closed) throw CancellationException()
                    OperationStatus.fromWireStatus(result["status"]?.string)?.let { status ->
                        store.resolve(operation.id, status, CanonicalJson.encodeBytes(result))
                    }
                } catch (rejected: RemoteRPCException.Rejected) {
                    if (rejected.code != "uncertain") {
                        store.resolve(operation.id, OperationStatus.Rejected, null)
                    } else {
                        throw rejected
                    }
                }
            }
            operations = store.snapshot().operations
            val projectsValue = connection.request(RemoteMethod.ProjectList)
            val data = projectsValue["data"]?.array ?: throw ProtocolIncompatibleException()
            projects = data
            if (record.accountID != null) {
                loadList(null, connection)
            } else {
                if (record.grant.sessionIDs.isNotEmpty()) loadList(null, connection)
                for (project in record.grant.projectIDs) loadList(project, connection)
            }
        } finally {
            writes.decrementAndGet()
        }
    }

    private suspend fun loadList(
        project: String?,
        connection: HubConnection,
        more: Boolean = false,
        search: String? = null,
    ) {
        val key = project ?: ""
        val payload = linkedMapOf<String, JsonValue>("limit" to JsonValue.of(100))
        if (search != null) payload["search"] = JsonValue.of(search)
        else if (more) next[key]?.let { payload["cursor"] = JsonValue.of(it) }
        val result = connection.request(RemoteMethod.SessionList, projectID = project, payload = JsonValue.Obj(payload))
        if (closed) throw CancellationException()
        val data = result["data"]?.array ?: throw ProtocolIncompatibleException()
        val values = data.map { SessionSummary.parse(it) }
        lists = lists + (key to if (more) (lists[key] ?: emptyList()) + values else values)
        next = next + (key to (result["cursor"]?.get("next")?.string ?: ""))
    }

    suspend fun refreshLists(more: String? = null, search: String? = null) {
        val current = connection
        if (!ready || current == null) return
        try {
            if (more != null) {
                loadList(more.ifEmpty { null }, current, more = true)
                return
            }
            if (record.accountID != null) {
                loadList(null, current, search = search)
            } else {
                if (record.grant.sessionIDs.isNotEmpty()) loadList(null, current, search = search)
                for (project in record.grant.projectIDs) loadList(project, current, search = search)
            }
        } catch (error: Throwable) {
            this.error = userMessage(error)
        }
    }

    suspend fun reconcileOperations() {
        val current = connection
        if (!ready || current == null) return
        beginWrite()
        try {
            for (operation in store.reconciliation()) {
                val result = current.request(
                    RemoteMethod.OperationGet,
                    sessionID = operation.target.sessionID,
                    projectID = operation.target.projectID,
                    payload = JsonValue.obj("operationID" to JsonValue.of(operation.id.toString().lowercase())),
                )
                if (closed) throw CancellationException()
                OperationStatus.fromWireStatus(result["status"]?.string)?.let { status ->
                    store.resolve(operation.id, status, CanonicalJson.encodeBytes(result))
                }
            }
            operations = store.snapshot().operations
        } catch (error: Throwable) {
            this.error = userMessage(error)
        } finally {
            endWrite()
        }
    }

    fun session(summary: SessionSummary): RemoteSession {
        sessions[summary.id]?.let { return it }
        val value = RemoteSession(summary, this)
        sessions[summary.id] = value
        return value
    }

    suspend fun mutate(
        method: RemoteMethod,
        kind: OperationKind,
        target: OperationTarget,
        payload: JsonValue,
        operationID: UUID = UUID.randomUUID(),
    ): JsonValue {
        val key = target.sessionID ?: "project:" + (target.projectID ?: "")
        val current = connection
        if (!ready || sendingTargets.contains(key) || current == null) throw RemoteRPCException.Disconnected()
        beginWrite()
        sendingTargets = sendingTargets + key
        try {
            val operation = PendingOperation(
                id = operationID,
                scope = store.scope,
                target = target,
                kind = kind,
                payload = CanonicalJson.encodeBytes(payload),
                createdAt = System.currentTimeMillis(),
            )
            store.prepare(operation)
            if (closed) throw CancellationException()
            store.markSending(operation.id)
            try {
                val result = current.request(
                    method,
                    sessionID = target.sessionID,
                    projectID = target.projectID,
                    operationID = operation.id,
                    payload = payload,
                )
                val status = OperationStatus.fromWireStatus(result["status"]?.string)
                    ?: throw ProtocolIncompatibleException()
                store.resolve(operation.id, status, CanonicalJson.encodeBytes(result))
                operations = store.snapshot().operations
                if (status == OperationStatus.Rejected || status == OperationStatus.OutcomeUnknown) {
                    throw RemoteRPCException.Rejected(result["code"]?.string ?: "uncertain")
                }
                return result
            } catch (error: Throwable) {
                operations = runCatching { store.snapshot().operations }.getOrDefault(operations)
                throw error
            }
        } finally {
            sendingTargets = sendingTargets - key
            endWrite()
        }
    }

    val canConfigureProviders: Boolean
        get() = RemotePermission.ProviderConfigure in record.grant.permissions

    suspend fun loadProviders() {
        if (!ready) return
        try {
            providers = ProviderDirectory.parse(request(RemoteMethod.ProviderList)) ?: throw ProtocolIncompatibleException()
            providersError = null
        } catch (error: Throwable) {
            providersError = userMessage(error)
        }
    }

    suspend fun connectProviderKey(providerID: String, key: String) {
        configure(
            RemoteMethod.ProviderConnectKey,
            JsonValue.obj("providerID" to JsonValue.of(providerID), "key" to JsonValue.of(key)),
        )
    }

    suspend fun disconnectProvider(providerID: String) {
        configure(RemoteMethod.ProviderDisconnect, JsonValue.obj("providerID" to JsonValue.of(providerID)))
    }

    suspend fun setDefaultModel(model: ModelChoice) {
        configure(
            RemoteMethod.ModelDefault,
            JsonValue.obj(
                "providerID" to JsonValue.of(model.providerID),
                "modelID" to JsonValue.of(model.modelID),
            ),
        )
    }

    /** Provider writes carry a fresh operation id but stay out of the ledger: reconcile by re-reading. */
    private suspend fun configure(method: RemoteMethod, payload: JsonValue) {
        val result = request(method, operationID = UUID.randomUUID(), payload = payload)
        loadProviders()
        if (result["status"]?.string != "completed") {
            throw RemoteRPCException.Rejected(result["code"]?.string ?: "uncertain")
        }
    }

    suspend fun loadInbox() {
        if (!ready) return
        try {
            val value = request(RemoteMethod.PendingList)
            val data = value["data"]?.array ?: throw ProtocolIncompatibleException()
            inbox = data.map { InboxEntry.parse(it) }
            inboxError = null
        } catch (error: Throwable) {
            inboxError = userMessage(error)
        }
    }

    fun currentAddress(sessionID: String): SessionAddress =
        SessionAddress(record.host.target.hostID, runtimeID, sessionID)

    fun updateRuntime(id: String) {
        runtimeID = id
    }

    fun isClosed(): Boolean = closed

    fun fallbackProjectEntries(): List<BrowseEntry> {
        val result = mutableListOf<BrowseEntry>()
        val seen = mutableSetOf<String>()
        for (project in projects) {
            for (directory in project["directories"]?.array ?: emptyList()) {
                val rawID = directory["id"]?.string?.trim().orEmpty()
                if (rawID.isEmpty() || !seen.add(rawID.lowercase())) continue
                val path = directory["path"]?.string ?: rawID
                val name = directory["name"]?.string ?: rawID
                val kind = if (path.length <= 3 && path.contains(":")) "drive" else "folder"
                result += BrowseEntry(name = name, path = path, kind = kind, childCount = null)
            }
        }
        return result
    }

    suspend fun listDirectory(path: String): Pair<String, List<BrowseEntry>> {
        if (!capabilities.supportsFileSearch) {
            return if (path.isEmpty()) record.host.label to fallbackProjectEntries() else path to emptyList()
        }
        val response = request(
            method = RemoteMethod.FsList,
            payload = JsonValue.obj("path" to JsonValue.of(path)),
            timeoutMs = 20_000L,
        )
        val currentName = response["name"]?.string?.takeIf { it.isNotEmpty() }
            ?: if (path.isEmpty()) record.host.label else path
        val entries = (response["entries"]?.array ?: emptyList()).mapNotNull { item ->
            val name = item["name"]?.string?.takeIf { it.isNotEmpty() } ?: return@mapNotNull null
            val itemPath = item["path"]?.string?.takeIf { it.isNotEmpty() } ?: return@mapNotNull null
            val kind = item["kind"]?.string ?: "folder"
            val count = item["childCount"]?.long?.toInt()
            BrowseEntry(name = name, path = itemPath, kind = kind, childCount = count)
        }
        return currentName to entries
    }

    suspend fun createTerminalOrSession(directoryID: String, fallbackProjectID: String? = null): String? {
        val labelLower = record.host.label.lowercase()
        val isDesktopHost = labelLower.contains("(desktop)") || labelLower.contains("（desktop）") ||
            (ready && projects.none { it["id"]?.string == "mtty" } && lists.values.flatten().none { it.isTerminal })
        if (isDesktopHost) {
            val targetProjectID = fallbackProjectID ?: "default"
            val created = mutate(
                RemoteMethod.SessionCreate,
                OperationKind.SessionCreate,
                OperationTarget.ofProject(record.host.target.hostID, runtimeID, targetProjectID),
                JsonValue.obj("kind" to JsonValue.of("miao"), "directoryID" to JsonValue.of(directoryID)),
            )
            refreshLists()
            return created["data"]?.get("id")?.string
        }
        try {
            val created = mutate(
                RemoteMethod.SessionCreate,
                OperationKind.SessionCreate,
                OperationTarget.ofProject(record.host.target.hostID, runtimeID, "mtty"),
                JsonValue.obj("kind" to JsonValue.of("terminal"), "directoryID" to JsonValue.of(directoryID)),
            )
            refreshLists()
            return created["data"]?.get("id")?.string
        } catch (rejected: RemoteRPCException.Rejected) {
            if (rejected.code != "mtty_pane_new_unavailable") throw rejected
            val projectID = fallbackProjectID ?: projects.firstOrNull()?.get("id")?.string ?: throw rejected
            val created = mutate(
                RemoteMethod.SessionCreate,
                OperationKind.SessionCreate,
                OperationTarget.ofProject(record.host.target.hostID, runtimeID, projectID),
                JsonValue.obj("directoryID" to JsonValue.of(directoryID)),
            )
            refreshLists()
            return created["data"]?.get("id")?.string
        }
    }

    suspend fun closeOrRemoveSession(summary: SessionSummary): Boolean {
        return try {
            session(summary).command(RemoteMethod.SessionRemove, OperationKind.SessionRemove, JsonValue.obj())
            refreshLists()
            true
        } catch (failure: Throwable) {
            error = userMessage(failure)
            false
        }
    }

    suspend fun loadSelection(sessionID: String, isTerminal: Boolean): SessionSelection {
        val value = request(RemoteMethod.SelectionList, sessionID = sessionID, timeoutMs = 20_000L)
        return SessionSelection.parse(value, isTerminalSession = isTerminal)
    }

    suspend fun runInspectionCommand(sessionID: String, command: String): CommandInspectionResult {
        val response = request(
            method = RemoteMethod.SessionCommand,
            sessionID = sessionID,
            operationID = UUID.randomUUID(),
            payload = JsonValue.obj("command" to JsonValue.of(command)),
            timeoutMs = 45_000L,
        )
        return CommandInspectionResult.parse(response, fallbackCommand = command)
    }

    fun cachedRemoteFileProbe(path: String): RemoteFileProbeResult? {
        val trimmed = path.trim()
        if (trimmed.isEmpty()) return null
        return fileStatCache[trimmed]?.result
    }

    fun isImmutableUploadPath(path: String): Boolean {
        val normalized = path.replace('\\', '/').lowercase()
        return normalized.contains("/uploads/up_") || normalized.contains("/uploads/msg_remote_")
    }

    private fun sha256Hex(input: String, byteLen: Int): String {
        val digest = MessageDigest.getInstance("SHA-256").digest(input.toByteArray(Charsets.UTF_8))
        return digest.take(byteLen).joinToString("") { "%02x".format(it) }
    }

    private fun sanitizeFileName(name: String): String =
        name.replace('/', '_').replace('\\', '_').replace(':', '_').ifBlank { "file.bin" }

    private fun immutableUploadDestination(remotePath: String, name: String): File {
        val key = "v2|${record.host.target.hostID}|$remotePath"
        val dir = File(File(cacheRoot, "uploads"), sha256Hex(key, 16))
        dir.mkdirs()
        return File(dir, sanitizeFileName(name))
    }

    private fun previewCacheDestination(resolvedPath: String, size: Long, mtimeMs: Long?, name: String): File {
        if (isImmutableUploadPath(resolvedPath)) {
            return immutableUploadDestination(resolvedPath, name)
        }
        val key = "v2|${record.host.target.hostID}|$resolvedPath|$size|${mtimeMs ?: 0L}"
        val dir = File(File(cacheRoot, "files"), sha256Hex(key, 12))
        dir.mkdirs()
        return File(dir, sanitizeFileName(name))
    }

    fun seedUploadedFileCache(remotePath: String, name: String, mimeType: String, bytes: ByteArray) {
        val trimmed = remotePath.trim()
        if (trimmed.isEmpty() || bytes.isEmpty() || bytes.size > 25 * 1024 * 1024) return
        val dest = runCatching { immutableUploadDestination(trimmed, name) }.getOrNull() ?: return
        runCatching {
            val tmp = File(dest.parentFile, ".${UUID.randomUUID()}.tmp")
            tmp.writeBytes(bytes)
            if (dest.exists()) dest.delete()
            if (!tmp.renameTo(dest)) {
                tmp.copyTo(dest, overwrite = true)
                tmp.delete()
            }
            val downloaded = RemoteDownloadedFile(
                remotePath = trimmed,
                localFile = dest,
                name = name.ifBlank { pathLastComponent(trimmed).ifBlank { "file.bin" } },
                size = bytes.size.toLong(),
                mimeType = mimeType.ifBlank { guessMimeType(name) },
            )
            filePrefetchCache[trimmed] = CachedDownloadedFile(downloaded, System.currentTimeMillis())
        }
    }

    fun cachedDownloadedFile(path: String): RemoteDownloadedFile? {
        val trimmed = path.trim()
        if (trimmed.isEmpty()) return null
        // Only immutable upload paths may bypass host metadata validation; mutable workspace
        // paths always revalidate size + mtimeMs via fsDownload(init) to prevent stale/cross-wired images.
        if (!isImmutableUploadPath(trimmed)) return null
        filePrefetchCache[trimmed]?.let { entry ->
            if (entry.file.localFile.exists() && (entry.file.size == 0L || entry.file.localFile.length() > 0L)) {
                return entry.file
            }
            filePrefetchCache.remove(trimmed)
        }
        val fileName = pathLastComponent(trimmed).ifBlank { "file.bin" }
        val dest = runCatching { immutableUploadDestination(trimmed, fileName) }.getOrNull()
        if (dest != null && dest.exists() && dest.length() > 0L) {
            val hydrated = RemoteDownloadedFile(
                remotePath = trimmed,
                localFile = dest,
                name = fileName,
                size = dest.length(),
                mimeType = guessMimeType(fileName),
            )
            filePrefetchCache[trimmed] = CachedDownloadedFile(hydrated, System.currentTimeMillis())
            return hydrated
        }
        return null
    }

    suspend fun probeRemoteFile(path: String): RemoteFileProbeResult {
        val trimmed = path.trim()
        if (trimmed.isEmpty()) return RemoteFileProbeResult.Missing
        fileStatCache[trimmed]?.let { entry ->
            if (isImmutableUploadPath(trimmed) || System.currentTimeMillis() - entry.cachedAtMs < WORKSPACE_FILE_CACHE_TTL_MS) {
                return entry.result
            }
        }
        if (!ready || RemotePermission.Prompt !in record.grant.permissions) return RemoteFileProbeResult.Unavailable
        return try {
            val result = request(
                method = RemoteMethod.FsDownload,
                payload = JsonValue.obj(
                    "action" to JsonValue.of("stat"),
                    "path" to JsonValue.of(trimmed),
                ),
                timeoutMs = 15_000L,
            )
            val nowMs = System.currentTimeMillis()
            val exists = result["exists"]?.bool == true
            val isFile = result["isFile"]?.bool == true
            val resolvedPath = result["path"]?.string
            val name = result["name"]?.string
            if (!exists || !isFile || resolvedPath.isNullOrEmpty() || name.isNullOrEmpty()) {
                fileStatCache[trimmed] = CachedFileStat(RemoteFileProbeResult.Missing, nowMs)
                return RemoteFileProbeResult.Missing
            }
            val size = (result["size"]?.long ?: 0L).coerceAtLeast(0L)
            val mtimeMs = result["mtimeMs"]?.long
            val mimeType = result["mimeType"]?.string ?: guessMimeType(name)
            val meta = RemoteFileMetadata(resolvedPath, name, size, mimeType, mtimeMs)
            val found = RemoteFileProbeResult.Found(meta)
            val statEntry = CachedFileStat(found, nowMs)
            fileStatCache[trimmed] = statEntry
            fileStatCache[resolvedPath] = statEntry

            val inlineB64 = result["inlineData"]?.string
            if (!inlineB64.isNullOrEmpty()) {
                withContext(Dispatchers.IO) {
                    val bytes = decodeStandardBase64OrNull(inlineB64)
                    if (bytes != null && bytes.size.toLong() == size) {
                        val dest = previewCacheDestination(resolvedPath, size, mtimeMs, name)
                        dest.writeBytes(bytes)
                        val downloaded = RemoteDownloadedFile(
                            remotePath = resolvedPath,
                            localFile = dest,
                            name = name,
                            size = bytes.size.toLong(),
                            mimeType = mimeType,
                        )
                        val cacheEntry = CachedDownloadedFile(downloaded, nowMs)
                        filePrefetchCache[trimmed] = cacheEntry
                        filePrefetchCache[resolvedPath] = cacheEntry
                    }
                }
            }
            found
        } catch (_: Throwable) {
            RemoteFileProbeResult.Unavailable
        }
    }

    suspend fun downloadRemoteFileToTemp(
        path: String,
        onProgress: (Float) -> Unit = {},
    ): RemoteDownloadedFile {
        val trimmed = path.trim()
        cachedDownloadedFile(trimmed)?.let {
            onProgress(1f)
            return it
        }
        inFlightDownloads[trimmed]?.let { existing ->
            val result = existing.await()
            onProgress(1f)
            return result
        }
        val deferred = CompletableDeferred<RemoteDownloadedFile>()
        val raced = inFlightDownloads.putIfAbsent(trimmed, deferred)
        if (raced != null) {
            val result = raced.await()
            onProgress(1f)
            return result
        }
        return try {
            val downloaded = performDownloadRemoteFile(trimmed, onProgress)
            deferred.complete(downloaded)
            downloaded
        } catch (t: Throwable) {
            deferred.completeExceptionally(t)
            throw t
        } finally {
            inFlightDownloads.remove(trimmed, deferred)
        }
    }

    private suspend fun performDownloadRemoteFile(
        path: String,
        onProgress: (Float) -> Unit,
    ): RemoteDownloadedFile {
        cachedDownloadedFile(path)?.let {
            onProgress(1f)
            return it
        }
        if (!ready) throw RemoteRPCException.Disconnected()
        val initRes = request(
            method = RemoteMethod.FsDownload,
            payload = JsonValue.obj(
                "action" to JsonValue.of("init"),
                "path" to JsonValue.of(path),
            ),
            timeoutMs = 20_000L,
        )
        val trimmedPath = path.trim()
        val resolvedPath = initRes["path"]?.string ?: throw RemoteRPCException.Malformed()
        val name = initRes["name"]?.string ?: throw RemoteRPCException.Malformed()
        val size = (initRes["size"]?.long ?: 0L).coerceAtLeast(0L)
        val mtimeMs = initRes["mtimeMs"]?.long
        val mimeType = initRes["mimeType"]?.string ?: guessMimeType(name)
        val chunkBytes = (initRes["chunkBytes"]?.long?.toInt() ?: (92 * 1024)).coerceIn(4096, 92 * 1024)
        val freshMeta = RemoteFileMetadata(resolvedPath, name, size, mimeType, mtimeMs)
        val statEntry = CachedFileStat(RemoteFileProbeResult.Found(freshMeta), System.currentTimeMillis())
        fileStatCache[trimmedPath] = statEntry
        fileStatCache[resolvedPath] = statEntry
        val immutable = isImmutableUploadPath(resolvedPath) || isImmutableUploadPath(trimmedPath)
        val dest = withContext(Dispatchers.IO) { previewCacheDestination(resolvedPath, size, mtimeMs, name) }

        val inlineB64 = initRes["inlineData"]?.string
        if (!inlineB64.isNullOrEmpty()) {
            val bytes = decodeStandardBase64OrNull(inlineB64) ?: throw RemoteRPCException.Malformed()
            if (bytes.size.toLong() != size) throw RemoteRPCException.Malformed()
            withContext(Dispatchers.IO) { dest.writeBytes(bytes) }
            val downloaded = RemoteDownloadedFile(resolvedPath, dest, name, bytes.size.toLong(), mimeType)
            if (immutable) {
                val cacheEntry = CachedDownloadedFile(downloaded, System.currentTimeMillis())
                filePrefetchCache[trimmedPath] = cacheEntry
                filePrefetchCache[resolvedPath] = cacheEntry
            }
            onProgress(1f)
            return downloaded
        }

        if (dest.exists() && dest.length() == size && size > 0L) {
            val downloaded = RemoteDownloadedFile(resolvedPath, dest, name, size, mimeType)
            if (immutable) {
                val cacheEntry = CachedDownloadedFile(downloaded, System.currentTimeMillis())
                filePrefetchCache[trimmedPath] = cacheEntry
                filePrefetchCache[resolvedPath] = cacheEntry
            }
            onProgress(1f)
            return downloaded
        }

        val now = System.currentTimeMillis()
        if (size >= 1_048_576L && now >= lanUnreachableUntilMs) {
            val direct = initRes["direct"] as? JsonValue.Obj
            val token = direct?.get("token")?.string.orEmpty()
            val urls = direct?.get("urls")?.array?.mapNotNull { it.string } ?: emptyList()
            if (token.isNotEmpty() && urls.isNotEmpty()) {
                val lanUrl = probeLanDownloadUrl(urls)
                if (lanUrl != null) {
                    val ok = runCatching {
                        streamDirectDownload(lanUrl, token, dest, size, onProgress)
                    }.isSuccess
                    if (ok) {
                        val downloaded = RemoteDownloadedFile(resolvedPath, dest, name, size, mimeType)
                        if (immutable) {
                            val cacheEntry = CachedDownloadedFile(downloaded, System.currentTimeMillis())
                            filePrefetchCache[trimmedPath] = cacheEntry
                            filePrefetchCache[resolvedPath] = cacheEntry
                        }
                        onProgress(1f)
                        return downloaded
                    } else {
                        dest.delete()
                    }
                } else {
                    lanUnreachableUntilMs = System.currentTimeMillis() + 300_000L
                }
            }
        }

        // Encrypted relay fallback: 6 concurrent pipelined chunks via hub.mtty.dev
        val tempPart = File(dest.parentFile, ".${UUID.randomUUID()}.part")
        try {
            if (size == 0L) {
                withContext(Dispatchers.IO) { tempPart.writeBytes(ByteArray(0)) }
                onProgress(1f)
            } else {
                val ranges = mutableListOf<Pair<Long, Int>>()
                var cursor = 0L
                while (cursor < size) {
                    val len = minOf(chunkBytes.toLong(), size - cursor).toInt()
                    ranges += cursor to len
                    cursor += len
                }
                // Keep relay download concurrency at 4 (~512 KiB peak in-flight) so concurrent
                // chunks + session.events stay safely below mhub's 1 MiB MAX_BUFFERED_BYTES cap.
                val semaphore = Semaphore(4)
                val completed = AtomicLong(0L)
                val writeLock = Any()
                withContext(Dispatchers.IO) {
                    RandomAccessFile(tempPart, "rw").use { raf ->
                        raf.setLength(size)
                        coroutineScope {
                            ranges.map { (offset, length) ->
                                async(Dispatchers.IO) {
                                    semaphore.withPermit {
                                        val chunkRes = request(
                                            method = RemoteMethod.FsDownload,
                                            payload = JsonValue.obj(
                                                "action" to JsonValue.of("chunk"),
                                                "path" to JsonValue.of(resolvedPath),
                                                "offset" to JsonValue.of(offset),
                                                "length" to JsonValue.of(length.toLong()),
                                            ),
                                            timeoutMs = 25_000L,
                                        )
                                        val b64 = chunkRes["data"]?.string.orEmpty()
                                        val bytes = if (b64.isEmpty()) ByteArray(0) else {
                                            decodeStandardBase64OrNull(b64) ?: throw RemoteRPCException.Malformed()
                                        }
                                        if (bytes.isEmpty() && length > 0) {
                                            throw RemoteRPCException.Malformed()
                                        }
                                        if (bytes.isNotEmpty()) {
                                            synchronized(writeLock) {
                                                raf.seek(offset)
                                                raf.write(bytes)
                                            }
                                            val doneBytes = completed.addAndGet(bytes.size.toLong())
                                            val pct = (doneBytes.toFloat() / size.toFloat()).coerceIn(0f, 1f)
                                            withContext(Dispatchers.Main.immediate) { onProgress(pct) }
                                        }
                                    }
                                }
                            }.awaitAll()
                        }
                    }
                }
                if (completed.get() != size) {
                    throw RemoteRPCException.Malformed()
                }
            }
            withContext(Dispatchers.IO) {
                if (dest.exists()) dest.delete()
                if (!tempPart.renameTo(dest)) {
                    tempPart.copyTo(dest, overwrite = true)
                    tempPart.delete()
                }
            }
        } finally {
            if (tempPart.exists()) tempPart.delete()
        }

        val downloaded = RemoteDownloadedFile(resolvedPath, dest, name, size, mimeType)
        if (immutable) {
            val cacheEntry = CachedDownloadedFile(downloaded, System.currentTimeMillis())
            filePrefetchCache[trimmedPath] = cacheEntry
            filePrefetchCache[resolvedPath] = cacheEntry
        }
        onProgress(1f)
        return downloaded
    }

    private suspend fun probeLanDownloadUrl(rawUrls: List<String>): String? = withContext(Dispatchers.IO) {
        val pairs = rawUrls.mapNotNull { raw ->
            runCatching {
                val uri = URI(raw)
                val host = uri.host ?: return@runCatching null
                if (host.startsWith("127.") || host.startsWith("169.254.") || host.equals("localhost", ignoreCase = true)) {
                    return@runCatching null
                }
                val port = if (uri.port == -1) "" else ":${uri.port}"
                val health = "${uri.scheme}://$host$port/health"
                raw to health
            }.getOrNull()
        }
        if (pairs.isEmpty()) return@withContext null
        withTimeoutOrNull(450L) {
            val winner = CompletableDeferred<String?>()
            coroutineScope {
                val jobs = pairs.map { (target, health) ->
                    launch(Dispatchers.IO) {
                        val ok = runCatching {
                            val req = Request.Builder().url(health).get().build()
                            lanProbeHttp.newCall(req).execute().use { it.isSuccessful }
                        }.getOrDefault(false)
                        if (ok) winner.complete(target)
                    }
                }
                launch {
                    jobs.forEach { it.join() }
                    winner.complete(null)
                }
                val result = winner.await()
                jobs.forEach { it.cancel() }
                result
            }
        }
    }

    private suspend fun streamDirectDownload(
        url: String,
        token: String,
        dest: File,
        expectedSize: Long,
        onProgress: (Float) -> Unit,
    ) = withContext(Dispatchers.IO) {
        val req = Request.Builder()
            .url(url)
            .get()
            .header("Authorization", "Bearer $token")
            .build()
        lanDownloadHttp.newCall(req).execute().use { resp ->
            if (!resp.isSuccessful) throw RemoteRPCException.Disconnected()
            val body = resp.body ?: throw RemoteRPCException.Disconnected()
            val total = if (expectedSize > 0L) expectedSize else body.contentLength().coerceAtLeast(1L)
            val tempPart = File(dest.parentFile, ".${UUID.randomUUID()}.lan")
            try {
                var received = 0L
                body.byteStream().use { input ->
                    tempPart.outputStream().use { output ->
                        val buf = ByteArray(64 * 1024)
                        while (true) {
                            val read = input.read(buf)
                            if (read <= 0) break
                            output.write(buf, 0, read)
                            received += read
                            val pct = (received.toFloat() / total.toFloat()).coerceIn(0f, 0.99f)
                            withContext(Dispatchers.Main.immediate) { onProgress(pct) }
                        }
                    }
                }
                if (expectedSize > 0L && received != expectedSize) {
                    throw RemoteRPCException.Malformed()
                }
                if (dest.exists()) dest.delete()
                if (!tempPart.renameTo(dest)) {
                    tempPart.copyTo(dest, overwrite = true)
                    tempPart.delete()
                }
            } finally {
                if (tempPart.exists()) tempPart.delete()
            }
        }
    }

    companion object {
        private val lanProbeHttp: OkHttpClient by lazy {
            OkHttpClient.Builder()
                .connectTimeout(400, TimeUnit.MILLISECONDS)
                .readTimeout(400, TimeUnit.MILLISECONDS)
                .build()
        }
        private val lanDownloadHttp: OkHttpClient by lazy {
            OkHttpClient.Builder()
                .connectTimeout(15, TimeUnit.SECONDS)
                .readTimeout(120, TimeUnit.SECONDS)
                .build()
        }
    }
}

fun userMessage(error: Throwable): String = when (error) {
    is dev.miao.core.PairingException -> "配对未完成或授权结果待核对，请在电脑上检查设备状态"
    is dev.miao.core.ClientStateException -> "设备数据无法读取或保存，请解锁设备后重试"
    is AuthorizationBlockedException -> "授权或协议需要核对，请检查电脑上的设备接入状态"
    is ProtocolIncompatibleException -> "请更新电脑和 App 的版本"
    is RemoteRPCException.Rejected -> when (error.code) {
        "uncertain" -> "操作结果待核对，不会自动重新发送"
        "unsupported", "method_not_found" -> "当前会话或电脑端版本暂不支持此操作"
        "not_found" -> "目标会话或内容不存在，请刷新后重试"
        else -> "状态或授权已更新，请刷新后再试"
    }
    else -> "连接暂时不可用，已保留输入，请重新连接后核对结果"
}

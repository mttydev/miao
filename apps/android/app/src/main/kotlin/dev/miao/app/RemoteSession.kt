package dev.miao.app

import android.util.Log
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import dev.miao.core.CommandInspectionResult
import dev.miao.core.CanonicalJson
import dev.miao.core.Draft
import dev.miao.core.JsonValue
import dev.miao.core.LanUpload
import dev.miao.core.LiveSessionProjection
import dev.miao.core.OperationKind
import dev.miao.core.OperationTarget
import dev.miao.core.RemoteMethod
import dev.miao.core.RemoteRPCException
import dev.miao.core.SessionAddress
import dev.miao.core.SessionCheckpoint
import dev.miao.core.SessionSelection
import dev.miao.core.SessionTimeline
import java.util.UUID
import java.util.concurrent.TimeUnit
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.RequestBody.Companion.toRequestBody

data class CommandInspectionState(
    val id: UUID = UUID.randomUUID(),
    val command: String,
    val title: String,
    val loading: Boolean,
    val result: CommandInspectionResult? = null,
    val errorMessage: String? = null,
)

class RemoteSession(
    val summary: SessionSummary,
    private val client: HostClient,
) {
    private var runtimeID = client.runtime
    val address: SessionAddress get() = SessionAddress(client.record.host.target.hostID, runtimeID, summary.id)

    var timeline by mutableStateOf(SessionTimeline())
    private var displayedTimeline by mutableStateOf(SessionTimeline())
    var live by mutableStateOf<LiveSessionProjection?>(null)
    var pending by mutableStateOf<JsonValue>(JsonValue.Obj(emptyMap()))
    /**
     * Question IDs already answered or skipped on this device; suppresses
     * stale terminal-screen re-detection while scrollback catches up.
     */
    val answeredQuestionIDs: MutableSet<String> = mutableSetOf()
    var diff by mutableStateOf<JsonValue?>(null)
    var diffLoading by mutableStateOf(false)
    var diffError by mutableStateOf<String?>(null)
    var draft by mutableStateOf("")
    var loading by mutableStateOf(false)
    var loadingEarlier by mutableStateOf(false)
    var hasEarlierHistory by mutableStateOf(false)
    var historyRevision by mutableStateOf(0)
    @Volatile var userScrolling: Boolean = false
    var error by mutableStateOf<String?>(null)
    var queuedPrompts by mutableStateOf<List<QueuedPrompt>>(emptyList())
    var outbox by mutableStateOf<List<OutboxPrompt>>(emptyList())
    var selection by mutableStateOf<SessionSelection?>(null)
    var inspection by mutableStateOf<CommandInspectionState?>(null)
    var awaitingReply by mutableStateOf(false)
    var awaitingBaselineCount by mutableStateOf(0)

    private val revealedIDs = mutableSetOf<String>()
    private var viewers = 0
    private var epoch = 0
    private var draftRevision = 0
    private var initialHistoryLoaded = false
    private var wasRunning = false
    private var lastNotifiedPermissionId: String? = null
    private var lastNotifiedQuestionId: String? = null
    private var earliestSeq: Long? = null
    private var poll: Job? = null
    private var backfill: Job? = null
    private var draftTail: Job? = null
    private var lastLiveRevision: Long? = null
    private var lastLiveMessageID: String? = null
    private var lastSelectionRefreshAtMs: Long = 0L
    private var lastSurfacedFailureSeq: Long = 0L

    val visibleMessages: List<Map<String, JsonValue>>
        get() = live?.displaying(displayedTimeline.messages) ?: displayedTimeline.messages

    private fun install(nextTimeline: SessionTimeline, nextLive: LiveSessionProjection?) {
        val prevVisible = visibleMessages
        val timelineChanged = nextTimeline != timeline || nextTimeline != displayedTimeline
        timeline = nextTimeline
        displayedTimeline = nextTimeline
        live = nextLive
        if (timelineChanged || visibleMessages != prevVisible) {
            historyRevision += 1
        }
    }

    fun isRevealComplete(messageID: String): Boolean = revealedIDs.contains(messageID)
    fun markRevealComplete(messageID: String) { revealedIDs.add(messageID) }

    fun markQuestionAnswered(requestID: String) {
        val trimmed = requestID.trim()
        if (trimmed.isEmpty()) return
        answeredQuestionIDs.add(trimmed)
        pending = filteringAnsweredQuestions(pending)
    }

    private fun filteringAnsweredQuestions(value: JsonValue): JsonValue {
        if (answeredQuestionIDs.isEmpty()) return value
        val objectMap = value.objectMap ?: return value
        val questions = objectMap["questions"]?.array ?: return value
        val remaining = questions.filter { item ->
            val id = (item["id"]?.string ?: item["question_id"]?.string ?: "").trim()
            id.isEmpty() || !answeredQuestionIDs.contains(id)
        }
        if (remaining.size == questions.size) return value
        val updated = LinkedHashMap(objectMap)
        updated["questions"] = JsonValue.Arr(remaining)
        return JsonValue.Obj(updated)
    }

    fun updateRuntime(value: String) {
        if (runtimeID == value) return
        pause()
        runtimeID = value
        // Reset internal cursor so reconnect fetches latest-first (`tail: true`),
        // keeping `displayedTimeline` on screen until the fresh tail arrives.
        timeline = SessionTimeline()
        initialHistoryLoaded = false
        earliestSeq = null
        hasEarlierHistory = false
        loadingEarlier = false
        pending = JsonValue.Obj(emptyMap())
        loading = true
        if (viewers > 0 && client.ready) resume()
    }

    fun appear() {
        viewers += 1
        resume()
    }

    fun disappear() {
        viewers = (viewers - 1).coerceAtLeast(0)
        if (viewers == 0) pause()
    }

    fun pause() {
        epoch += 1
        poll?.cancel()
        poll = null
        backfill?.cancel()
        backfill = null
        loadingEarlier = false
        userScrolling = false
        live = null
    }

    suspend fun drain() {
        pause()
        draftTail?.join()
    }

    fun resume() {
        if (viewers == 0 || !client.ready || poll != null) return
        val generation = epoch
        val captured = address
        val revision = draftRevision

        // Auto-retry queued/pending outbox prompts waiting for reconnect
        val reconnectItems = outbox.filter { it.retryOnReconnect }
        for (item in reconnectItems) {
            client.scope.launch { submitOutbox(item, retrying = true) }
        }

        client.scope.launch { refreshSelection() }

        poll = client.scope.launch {
            try {
                val snapshot = client.store.snapshot()
                if (generation != epoch) return@launch
                val exact = snapshot.sessions.firstOrNull { it.address == captured }
                if (timeline.cursor == 0L && exact != null) {
                    val restored = withContext(Dispatchers.Default) {
                        SessionTimeline.fromJson(CanonicalJson.parse(exact.state))
                    }
                    if (generation != epoch) return@launch
                    if (restored.hasEarlier == null && restored.cursor > 0L) {
                        // Legacy checkpoint saved before reverse-pagination bounds were persisted:
                        // keep cached messages visible as a warm placeholder while `tail: true`
                        // recovers authoritative `hasEarlier` / `oldestSeq` without flashing blank.
                        if (restored.messages.isNotEmpty()) {
                            displayedTimeline = restored
                            historyRevision += 1
                        }
                    } else if (restored.messages.isNotEmpty() || restored.cursor > 0L) {
                        install(restored, nextLive = null)
                        val restoredHasEarlier = restored.hasEarlier == true && (restored.earliestSeq ?: 0L) > 1L
                        earliestSeq = if (restoredHasEarlier) restored.earliestSeq else null
                        hasEarlierHistory = restoredHasEarlier
                    }
                } else if (timeline.cursor == 0L && visibleMessages.isEmpty()) {
                    val fallback = snapshot.sessions
                        .filter { it.address.hostID == captured.hostID && it.address.sessionID == captured.sessionID }
                        .maxByOrNull { it.updatedAt }
                    if (fallback != null) {
                        val restored = try {
                            withContext(Dispatchers.Default) {
                                SessionTimeline.fromJson(CanonicalJson.parse(fallback.state))
                            }
                        } catch (cancel: CancellationException) {
                            throw cancel
                        } catch (_: Throwable) {
                            null
                        }
                        if (generation != epoch) return@launch
                        if (restored != null && restored.messages.isNotEmpty()) {
                            // When the host runtime restarted, show the previous cached transcript
                            // immediately as a warm placeholder while `tail: true` fetches fresh events.
                            displayedTimeline = restored
                            historyRevision += 1
                        }
                    }
                }
                if (draftRevision == revision && draftRevision == 0) {
                    draft = snapshot.drafts.firstOrNull { it.address == captured }?.text
                        ?: snapshot.drafts.lastOrNull {
                            it.address.hostID == captured.hostID && it.address.sessionID == captured.sessionID
                        }?.text
                        ?: ""
                }
                if (hasEarlierHistory && (earliestSeq ?: 0L) > 1L && backfill == null) {
                    startBackfillEarlier(generation, captured)
                }
                loading = true
                error = null
                var transientFailures = 0
                while (generation == epoch && client.ready) {
                    try {
                        val requestingTail = timeline.cursor == 0L
                        val reqFields = linkedMapOf<String, JsonValue>(
                            "after" to JsonValue.of(timeline.cursor),
                            "limit" to JsonValue.of(100),
                            "waitMs" to JsonValue.of(if (loading && !requestingTail) 0 else 10_000),
                        )
                        if (requestingTail) {
                            reqFields["tail"] = JsonValue.of(true)
                        }
                        val page = client.request(
                            RemoteMethod.SessionEvents,
                            sessionID = summary.id,
                            payload = JsonValue.Obj(reqFields),
                            timeoutMs = 35_000L,
                        )
                        if (generation != epoch) return@launch
                        transientFailures = 0
                        error = null
                        val projection = LiveSessionProjection(page["live"])
                        val base = timeline
                        val next = withContext(Dispatchers.Default) {
                            base.apply(page, summary.id)
                        }
                        if (generation != epoch) return@launch
                        val moreForward = page["hasMore"]?.bool == true
                        if (!initialHistoryLoaded && moreForward) {
                            // Legacy hosts that ignore `tail: true` replay forward from seq 1.
                            // Accumulate catch-up pages before installing so the user lands
                            // straight on the latest messages instead of watching oldest pages flash by.
                            timeline = next
                            loading = true
                            continue
                        }
                        val liveObj = page["live"]
                        val liveMsgID = liveObj?.get("messageID")?.string
                        val liveRev = liveObj?.get("revision")?.long
                        val pageCursor = page["cursor"]?.long

                        // When a terminal pane transitions between an AI transcript (agy/claude)
                        // and raw terminal screen (`mtty_screen_<paneID>`), reset the timeline
                        // and immediately refetch from cursor 0 so `exit` or launching an AI
                        // updates without waiting for a manual session switch.
                        val switchedToTerminalScreen = summary.isTerminal && base.cursor > 0L && (
                            (liveMsgID?.startsWith("mtty_screen_") == true &&
                                next.messages.none { it["id"]?.string == liveMsgID }) ||
                                (pageCursor != null && pageCursor < base.cursor && next.cursor == base.cursor)
                        )
                        val switchedFromTerminalScreen = summary.isTerminal &&
                            base.messages.any { it["id"]?.string?.startsWith("mtty_screen_") == true } &&
                            (next.messages.any { it["id"]?.string?.startsWith("mtty_screen_") != true } ||
                                (liveMsgID != null && !liveMsgID.startsWith("mtty_screen_")))
                        if (switchedToTerminalScreen || switchedFromTerminalScreen) {
                            timeline = SessionTimeline()
                            earliestSeq = null
                            hasEarlierHistory = false
                            lastLiveRevision = null
                            lastLiveMessageID = liveMsgID
                            awaitingReply = false
                            outbox = outbox.filterNot { it.status == OutboxStatus.ACCEPTED }
                            loading = true
                            client.scope.launch { refreshSelection() }
                            continue
                        }

                        val cursorAdvanced = next.cursor != base.cursor
                        val liveChanged = liveRev != null && liveRev != lastLiveRevision
                        val liveMessageSwitched = liveMsgID != lastLiveMessageID
                        lastLiveRevision = liveRev
                        lastLiveMessageID = liveMsgID
                        val inTerminalScreen = isTerminalScreenTimeline(next.messages, liveMsgID)
                        var boundedNext = next
                        var shouldStartBackfill = false
                        if (requestingTail) {
                            val oldest = page["oldestSeq"]?.long
                            if (page["hasEarlier"]?.bool == true && oldest != null && oldest > 1L) {
                                boundedNext = next.withHistoryBounds(hasEarlier = true, earliestSeq = oldest)
                                earliestSeq = oldest
                                hasEarlierHistory = true
                                shouldStartBackfill = true
                            } else if (!moreForward) {
                                boundedNext = next.withHistoryBounds(hasEarlier = false, earliestSeq = null)
                                earliestSeq = null
                                hasEarlierHistory = false
                            }
                        } else if (!initialHistoryLoaded && !moreForward && boundedNext.hasEarlier == null) {
                            boundedNext = next.withHistoryBounds(hasEarlier = false, earliestSeq = null)
                            earliestSeq = null
                            hasEarlierHistory = false
                        }
                        install(boundedNext, projection)
                        if (cursorAdvanced || (inTerminalScreen && liveChanged)) {
                            reconcileQueued()
                            reconcileAcceptedOutbox(terminalScreenUpdated = inTerminalScreen && liveChanged)
                        }
                        if (inTerminalScreen && liveChanged && awaitingReply) {
                            awaitingReply = false
                        }
                        if (summary.isTerminal && (cursorAdvanced || liveChanged || liveMessageSwitched)) {
                            val nowMs = System.currentTimeMillis()
                            if (liveMessageSwitched || nowMs - lastSelectionRefreshAtMs >= 1_500L) {
                                lastSelectionRefreshAtMs = nowMs
                                client.scope.launch { refreshSelection() }
                            }
                        }
                        loading = moreForward
                        if (!loading) initialHistoryLoaded = true
                        if (shouldStartBackfill) {
                            startBackfillEarlier(generation, captured)
                        }
                        if (cursorAdvanced || boundedNext.hasEarlier != base.hasEarlier || boundedNext.earliestSeq != base.earliestSeq) {
                            client.store.save(
                                SessionCheckpoint(captured, CanonicalJson.encodeBytes(boundedNext.toJson()), boundedNext.cursor, System.currentTimeMillis()),
                                allowReset = summary.isTerminal,
                            )
                            if (generation != epoch) return@launch
                        }
                        if (!loading) {
                            val value = client.request(RemoteMethod.SessionPending, sessionID = summary.id)
                            if (generation != epoch) return@launch
                            pending = filteringAnsweredQuestions(value)
                            reconcileSlashOutbox(pending)
                            emitTaskNotificationsIfNeeded()
                            if (pending["execution"]?.get("type")?.string != "running") {
                                val failMsg = pending["lastError"]?.get("message")?.string
                                val failSeq = pending["lastError"]?.get("seq")?.long ?: 0L
                                if (!failMsg.isNullOrBlank() && failSeq > lastSurfacedFailureSeq) {
                                    lastSurfacedFailureSeq = failSeq
                                    this@RemoteSession.error = failMsg
                                }
                            }
                        }
                    } catch (cancel: CancellationException) {
                        throw cancel
                    } catch (failure: Throwable) {
                        if (generation != epoch) return@launch
                        Log.w("MiaoRemote", "session poll failed (${summary.id}): ${failure::class.simpleName}: ${failure.message}")
                        val retryable = failure is RemoteRPCException.Timeout ||
                            failure is RemoteRPCException.Overloaded ||
                            (failure is RemoteRPCException.Disconnected && client.ready)
                        if (retryable && transientFailures < 3) {
                            transientFailures += 1
                            delay(transientFailures * 1_000L)
                            continue
                        }
                        throw failure
                    }
                }
            } catch (_: CancellationException) {
            } catch (failure: Throwable) {
                if (generation == epoch) {
                    live = null
                    loading = false
                    this@RemoteSession.error = userMessage(failure)
                }
            } finally {
                poll = null
                if (generation != epoch && viewers > 0 && client.ready) resume()
            }
        }
    }

    private fun latestAssistantPreview(): String? {
        for (message in displayedTimeline.messages.asReversed()) {
            if (message["info"]?.get("role")?.string != "assistant") continue
            val parts = message["parts"]?.array ?: continue
            val combined = parts
                .filter { it["type"]?.string == "text" }
                .mapNotNull { it["text"]?.string }
                .joinToString("\n")
                .trim()
            if (combined.isNotEmpty()) return combined
        }
        return null
    }

    private fun emitTaskNotificationsIfNeeded() {
        val isRunning = pending["execution"]?.get("type")?.string == "running"
        val permissions = pendingPermissions()
        val questions = pendingQuestions()
        val hostId = client.record.id.toString()
        val hostLabel = client.record.host.label

        val permId = permissions.firstOrNull()?.get("id")?.string
        if (!permId.isNullOrEmpty() && permId != lastNotifiedPermissionId) {
            lastNotifiedPermissionId = permId
            if (initialHistoryLoaded) {
                TaskNotifier.notifyRemoteEvent(
                    hostId = hostId,
                    hostLabel = hostLabel,
                    sessionId = summary.id,
                    sessionTitle = summary.title,
                    kind = RemoteNoticeKind.APPROVAL,
                )
            }
        } else if (permissions.isEmpty()) {
            lastNotifiedPermissionId = null
        }

        val questionId = questions.firstOrNull()?.get("id")?.string
        if (!questionId.isNullOrEmpty() && questionId != lastNotifiedQuestionId) {
            lastNotifiedQuestionId = questionId
            if (initialHistoryLoaded) {
                TaskNotifier.notifyRemoteEvent(
                    hostId = hostId,
                    hostLabel = hostLabel,
                    sessionId = summary.id,
                    sessionTitle = summary.title,
                    kind = RemoteNoticeKind.QUESTION,
                )
            }
        } else if (questions.isEmpty()) {
            lastNotifiedQuestionId = null
        }

        if (wasRunning && !isRunning && initialHistoryLoaded && error == null) {
            TaskNotifier.notifyRemoteEvent(
                hostId = hostId,
                hostLabel = hostLabel,
                sessionId = summary.id,
                sessionTitle = summary.title,
                kind = RemoteNoticeKind.COMPLETED,
                preview = latestAssistantPreview(),
            )
        }
        wasRunning = isRunning
    }

    fun retrySync() {
        error = null
        pause()
        if (viewers > 0 && client.ready) resume()
    }

    fun loadEarlier() {
        if (!client.ready || loadingEarlier || !hasEarlierHistory) return
        if ((earliestSeq ?: 0L) <= 1L) return
        startBackfillEarlier(epoch, address)
    }

    /**
     * Backfills earlier turns from newest to oldest (`before: earliestSeq`)
     * after the latest tail is already on screen, without interrupting live polling.
     */
    private fun startBackfillEarlier(generation: Int, captured: SessionAddress) {
        backfill?.cancel()
        backfill = client.scope.launch {
            loadingEarlier = true
            try {
                while (generation == epoch && client.ready && hasEarlierHistory) {
                    val before = earliestSeq ?: break
                    if (before <= 1L) break
                    val page = client.request(
                        RemoteMethod.SessionEvents,
                        sessionID = summary.id,
                        payload = JsonValue.obj(
                            "before" to JsonValue.of(before),
                            "limit" to JsonValue.of(100),
                        ),
                        timeoutMs = 25_000L,
                    )
                    if (generation != epoch) return@launch
                    val current = timeline
                    val updated = withContext(Dispatchers.Default) {
                        current.prependEarlier(page, summary.id)
                    }
                    if (generation != epoch) return@launch
                    while (userScrolling && generation == epoch && client.ready) {
                        delay(120)
                    }
                    if (generation != epoch) return@launch
                    val mergedTimeline = if (timeline.cursor != current.cursor || timeline.messages.size != current.messages.size) {
                        timeline.prependEarlier(page, summary.id)
                    } else {
                        updated
                    }
                    val nextOldest = page["oldestSeq"]?.long
                    val nextHasEarlier = page["hasEarlier"]?.bool == true && nextOldest != null && nextOldest < before && nextOldest > 1L
                    val nextEarliestSeq = if (nextHasEarlier) nextOldest else null
                    val finalTimeline = mergedTimeline.withHistoryBounds(
                        hasEarlier = nextHasEarlier,
                        earliestSeq = nextEarliestSeq,
                    )
                    install(finalTimeline, live)
                    earliestSeq = nextEarliestSeq
                    hasEarlierHistory = nextHasEarlier
                    client.store.save(
                        SessionCheckpoint(captured, CanonicalJson.encodeBytes(finalTimeline.toJson()), finalTimeline.cursor, System.currentTimeMillis()),
                        allowReset = summary.isTerminal,
                    )
                }
            } catch (_: CancellationException) {
            } catch (_: Throwable) {
                // Stop background backfill quietly on transient errors; latest messages stay live.
            } finally {
                if (generation == epoch) {
                    loadingEarlier = false
                    backfill = null
                }
            }
        }
    }

    suspend fun refreshSelection() {
        if (!client.ready) return
        lastSelectionRefreshAtMs = System.currentTimeMillis()
        try {
            selection = client.loadSelection(summary.id, summary.isTerminal)
        } catch (_: Throwable) {
            // Optional on legacy hosts
        }
    }

    fun runInspection(command: String, title: String = if (command.trim() == "/usage") "智能体使用限额" else command) {
        if (!client.capabilities.supports("sessionCommands")) {
            inspection = CommandInspectionState(
                command = command,
                title = title,
                loading = false,
                errorMessage = "此电脑端 miao-remote 尚未更新，暂不支持 $command 查询，请更新电脑端后重试。",
            )
            return
        }
        val state = CommandInspectionState(command = command, title = title, loading = true)
        inspection = state
        client.scope.launch {
            try {
                val result = client.runInspectionCommand(summary.id, command)
                if (inspection?.id == state.id) {
                    inspection = state.copy(loading = false, result = result, title = result.title)
                }
            } catch (failure: Throwable) {
                Log.w("MiaoRemote", "inspection failed ($command): ${failure::class.simpleName}: ${failure.message}")
                if (inspection?.id == state.id) {
                    inspection = state.copy(loading = false, errorMessage = userMessage(failure))
                }
            }
        }
    }

    fun dismissInspection() {
        inspection = null
    }

    fun edit(text: String) {
        draftRevision += 1
        draft = text
        val previous = draftTail
        val captured = Draft(address, text)
        draftTail = client.scope.launch {
            previous?.join()
            try {
                client.store.save(captured)
            } catch (failure: Throwable) {
                this@RemoteSession.error = userMessage(failure)
            }
        }
    }

    suspend fun send(queue: Boolean, immediate: Boolean = false, attachments: List<ComposerAttachment> = emptyList()) {
        val text = draft
        if (text.trim().isEmpty() && attachments.isEmpty()) return
        if (!queue) {
            awaitingBaselineCount = visibleMessages.size
            awaitingReply = true
        }
        val item = OutboxPrompt(
            id = UUID.randomUUID(),
            text = text,
            queued = queue,
            immediate = immediate,
            attachments = attachments,
            status = OutboxStatus.SENDING,
        )
        outbox = outbox + item
        if (draft == text) edit("")
        submitOutbox(item, retrying = false)
    }

    suspend fun triggerImmediateSend(): Boolean {
        if (!client.ready) return false
        error = null
        return try {
            client.mutate(
                RemoteMethod.SessionPrompt,
                OperationKind.Prompt,
                OperationTarget.of(address),
                JsonValue.obj(
                    "text" to JsonValue.of(""),
                    "delivery" to JsonValue.of("immediate"),
                ),
            )
            true
        } catch (failure: Throwable) {
            error = userMessage(failure)
            false
        }
    }

    suspend fun retry(item: OutboxPrompt) {
        updateOutbox(item.id) { it.copy(status = OutboxStatus.SENDING, retryable = false, detail = null) }
        submitOutbox(outbox.firstOrNull { it.id == item.id } ?: item, retrying = true)
    }

    fun dismissOutbox(id: UUID) {
        outbox = outbox.filterNot { it.id == id }
        if (awaitingReply && outbox.none { it.status == OutboxStatus.SENDING || it.status == OutboxStatus.ACCEPTED }) {
            awaitingReply = false
        }
    }

    private fun updateOutbox(id: UUID, transform: (OutboxPrompt) -> OutboxPrompt) {
        outbox = outbox.map { if (it.id == id) transform(it) else it }
    }

    private suspend fun probeReachableLanUrl(rawUrls: List<String>): String? = withContext(Dispatchers.IO) {
        val candidates = LanUpload.selectCandidates(rawUrls)
        for (candidate in candidates) {
            val ok = runCatching {
                val req = Request.Builder().url(candidate.healthUrl).get().build()
                lanProbeClient.newCall(req).execute().use { it.isSuccessful }
            }.getOrDefault(false)
            if (ok) return@withContext candidate.uploadUrl
        }
        null
    }

    private suspend fun directUploadLan(attachment: ComposerAttachment, url: String, token: String): String =
        withContext(Dispatchers.IO) {
            val body = attachment.bytes.toRequestBody("application/octet-stream".toMediaType())
            val req = Request.Builder()
                .url(url)
                .put(body)
                .header("Authorization", "Bearer $token")
                .build()
            lanUploadClient.newCall(req).execute().use { resp ->
                if (!resp.isSuccessful) throw RemoteRPCException.Disconnected()
                val text = resp.body?.string().orEmpty()
                val parsed = CanonicalJson.parse(text.toByteArray())
                parsed["path"]?.string?.takeIf { it.isNotEmpty() } ?: throw RemoteRPCException.Malformed()
            }
        }

    private suspend fun uploadAttachment(attachment: ComposerAttachment, outboxID: UUID): String {
        val uploadID = "up_" + UUID.randomUUID().toString().replace("-", "").lowercase()
        val total = attachment.sizeBytes
        updateOutbox(outboxID) { it.copy(detail = "准备上传 ${attachment.name}…", uploadPercent = 0) }

        val initResponse = runCatching {
            client.request(
                RemoteMethod.SessionUpload,
                sessionID = summary.id,
                payload = JsonValue.obj(
                    "uploadID" to JsonValue.of(uploadID),
                    "phase" to JsonValue.of("init"),
                    "name" to JsonValue.of(attachment.name),
                    "mime" to JsonValue.of(attachment.mimeType),
                    "size" to JsonValue.of(total),
                ),
                timeoutMs = 25_000L,
            )
        }.getOrNull()

        val rawLanUrls = initResponse?.get("lanUrls")?.array?.mapNotNull { it.string } ?: emptyList()
        val token = initResponse?.get("token")?.string
        if (rawLanUrls.isNotEmpty() && !token.isNullOrEmpty() && total <= LanUpload.FOREGROUND_DIRECT_UPLOAD_MAX_BYTES) {
            val lanUrl = probeReachableLanUrl(rawLanUrls)
            if (lanUrl != null) {
                val direct = runCatching {
                    updateOutbox(outboxID) { it.copy(detail = "局域网直传 ${attachment.name}…", uploadPercent = 30) }
                    directUploadLan(attachment, lanUrl, token)
                }.getOrNull()
                if (direct != null) {
                    updateOutbox(outboxID) { it.copy(detail = "已上传 ${attachment.name}", uploadPercent = 100) }
                    return direct
                }
            }
        }

        val chunkSize = LanUpload.clampRelayChunkSize(initResponse?.get("chunkBytes")?.long?.toInt())
        var offset = 0
        while (offset < attachment.bytes.size || (offset == 0 && attachment.bytes.isEmpty())) {
            val end = (offset + chunkSize).coerceAtMost(attachment.bytes.size)
            val slice = attachment.bytes.copyOfRange(offset, end)
            val done = end >= attachment.bytes.size
            val resp = client.request(
                RemoteMethod.SessionUpload,
                sessionID = summary.id,
                payload = JsonValue.obj(
                    "uploadID" to JsonValue.of(uploadID),
                    "name" to JsonValue.of(attachment.name),
                    "mime" to JsonValue.of(attachment.mimeType),
                    "offset" to JsonValue.of(offset.toLong()),
                    "total" to JsonValue.of(total),
                    "done" to JsonValue.of(done),
                    "data" to JsonValue.of(encodeStandardBase64(slice)),
                ),
                timeoutMs = 25_000L,
            )
            offset = end
            val pct = if (total > 0) ((offset.toDouble() / total.toDouble()) * 100).toInt().coerceIn(0, 100) else 100
            updateOutbox(outboxID) { it.copy(detail = "上传中 ${attachment.name} ($pct%)", uploadPercent = pct) }
            if (done) {
                return resp["path"]?.string?.takeIf { it.isNotEmpty() } ?: throw RemoteRPCException.Malformed()
            }
        }
        throw RemoteRPCException.Malformed()
    }

    private suspend fun submitOutbox(item: OutboxPrompt, retrying: Boolean) {
        if (!client.ready) {
            updateOutbox(item.id) {
                it.copy(status = OutboxStatus.SENDING, retryable = true, retryOnReconnect = true, detail = "等待连接后自动发送…")
            }
            return
        }
        val inlineLimit = client.capabilities.maxAttachmentBytes ?: (256 * 1024)
        var promptText = item.text
        val inlineAttachments = mutableListOf<JsonValue>()
        val uploaded = item.uploadedPaths.toMutableList()
        var uploadCompleted = false

        try {
            if (item.attachments.isNotEmpty() && uploaded.isEmpty()) {
                for (att in item.attachments) {
                    if (!att.isVideo && att.sizeBytes <= inlineLimit) {
                        inlineAttachments += JsonValue.obj(
                            "name" to JsonValue.of(att.name),
                            "mime" to JsonValue.of(att.mimeType),
                            "data" to JsonValue.of(encodeStandardBase64(att.bytes)),
                        )
                    } else {
                        val savedPath = uploadAttachment(att, item.id)
                        client.seedUploadedFileCache(savedPath, att.name, att.mimeType, att.bytes)
                        uploaded += savedPath
                        updateOutbox(item.id) { it.copy(uploadedPaths = uploaded.toList()) }
                    }
                }
            }
            if (uploaded.isNotEmpty()) {
                val pathsBlock = uploaded.joinToString("\n") { "[attachment: $it]" }
                promptText = if (promptText.isBlank()) pathsBlock else "$promptText\n$pathsBlock"
            }
            if (!client.ready) {
                updateOutbox(item.id) {
                    it.copy(status = OutboxStatus.SENDING, retryable = true, retryOnReconnect = true, detail = "文件已上传，等待重连发送…")
                }
                return
            }
            uploadCompleted = true
            val delivery = when {
                item.immediate -> "immediate"
                item.queued -> "queue"
                else -> "steer"
            }
            val fields = linkedMapOf<String, JsonValue>(
                "text" to JsonValue.of(promptText),
                "delivery" to JsonValue.of(delivery),
            )
            if (inlineAttachments.isNotEmpty()) {
                fields["attachments"] = JsonValue.Arr(inlineAttachments)
            }
            client.mutate(
                RemoteMethod.SessionPrompt,
                OperationKind.Prompt,
                OperationTarget.of(address),
                JsonValue.Obj(fields),
                operationID = item.id,
            )
            if (item.queued) {
                queuedPrompts = queuedPrompts + QueuedPrompt(id = item.id.toString(), text = item.text, at = System.currentTimeMillis())
                outbox = outbox.filterNot { it.id == item.id }
                reconcileQueued()
            } else {
                updateOutbox(item.id) { it.copy(status = OutboxStatus.ACCEPTED, retryOnReconnect = false, detail = null, uploadPercent = null) }
                reconcileAcceptedOutbox()
                if (isTerminalCommand(item.text) || summary.isTerminal) {
                    probePendingAfterSlashCommand(refreshRuntime = summary.isTerminal)
                }
            }
            error = null
        } catch (failure: Throwable) {
            val waiting = !uploadCompleted && !client.ready
            if (waiting) {
                updateOutbox(item.id) {
                    it.copy(status = OutboxStatus.SENDING, retryable = true, retryOnReconnect = true, detail = "等待重连后继续发送…")
                }
                return
            }
            val uncertain = failure is RemoteRPCException.Rejected && failure.code == "uncertain"
            updateOutbox(item.id) {
                it.copy(
                    status = if (uncertain) OutboxStatus.UNCERTAIN else OutboxStatus.FAILED,
                    retryable = !uncertain,
                    retryOnReconnect = false,
                    detail = userMessage(failure),
                )
            }
            if (awaitingReply && outbox.none { it.status == OutboxStatus.SENDING || it.status == OutboxStatus.ACCEPTED }) {
                awaitingReply = false
            }
            error = userMessage(failure)
        }
    }

    private fun reconcileQueued() {
        if (queuedPrompts.isEmpty()) return
        val promoted = timeline.messages.mapNotNull { message ->
            if (message["type"]?.string == "user") message["text"]?.string else null
        }.toSet()
        queuedPrompts = queuedPrompts.filterNot { promoted.contains(it.text) }
    }

    private fun isTerminalCommand(raw: String): Boolean {
        val trimmed = raw.trim().lowercase()
        if (trimmed.startsWith("/")) return true
        if (!summary.isTerminal) return false
        val firstWord = trimmed.split(Regex("\\s+")).firstOrNull().orEmpty()
        return firstWord in setOf("exit", "quit", "logout", "miao", "agy", "claude", "codex", "gemini")
    }

    private fun isTerminalScreenTimeline(
        messages: List<Map<String, JsonValue>> = timeline.messages,
        liveMessageID: String? = lastLiveMessageID,
    ): Boolean =
        summary.isTerminal && (
            liveMessageID?.startsWith("mtty_screen_") == true ||
                messages.any { it["id"]?.string?.startsWith("mtty_screen_") == true }
        )

    private fun reconcileAcceptedOutbox(terminalScreenUpdated: Boolean = false) {
        if (outbox.isEmpty()) return
        val promoted = timeline.messages.mapNotNull { message ->
            if (message["type"]?.string == "user") message["text"]?.string else null
        }.toSet()
        outbox = outbox.filterNot { item ->
            item.status == OutboxStatus.ACCEPTED && (
                terminalScreenUpdated ||
                    promoted.contains(item.text) ||
                    item.uploadedPaths.any { p -> promoted.any { it.contains(p) } }
            )
        }
    }

    private fun reconcileSlashOutbox(pendingValue: JsonValue) {
        val inTerminalScreen = isTerminalScreenTimeline()
        val hasQuestion = (pendingValue["questions"]?.array ?: emptyList()).isNotEmpty()
        val isRunning = pendingValue["execution"]?.get("type")?.string == "running"
        if (!hasQuestion && isRunning) return
        if (outbox.any { it.status == OutboxStatus.ACCEPTED && (inTerminalScreen || isTerminalCommand(it.text)) }) {
            outbox = outbox.filterNot { item ->
                item.status == OutboxStatus.ACCEPTED && (inTerminalScreen || isTerminalCommand(item.text))
            }
        }
        if (!isRunning && awaitingReply && outbox.none { it.status == OutboxStatus.SENDING || it.status == OutboxStatus.ACCEPTED }) {
            awaitingReply = false
        }
    }

    private fun probePendingAfterSlashCommand(refreshRuntime: Boolean = false) {
        val generation = epoch
        val sessionID = summary.id
        client.scope.launch {
            delay(350L)
            if (generation != epoch || !client.ready) return@launch
            val value = runCatching {
                client.request(RemoteMethod.SessionPending, sessionID = sessionID)
            }.getOrNull()
            if (value != null && generation == epoch) {
                pending = filteringAnsweredQuestions(value)
                reconcileSlashOutbox(pending)
            }
            if (refreshRuntime && generation == epoch && client.ready) {
                delay(550L)
                if (generation == epoch && client.ready) refreshSelection()
                delay(1_200L)
                if (generation == epoch && client.ready) refreshSelection()
            }
        }
    }

    suspend fun command(method: RemoteMethod, kind: OperationKind, payload: JsonValue): Boolean {
        error = null
        return try {
            client.mutate(method, kind, OperationTarget.of(address), payload)
            true
        } catch (failure: Throwable) {
            error = userMessage(failure)
            false
        }
    }

    suspend fun reply(method: RemoteMethod, kind: OperationKind, payload: JsonValue): Boolean = command(method, kind, payload)

    fun clearQueued() {
        queuedPrompts = emptyList()
    }

    suspend fun replyPermission(permissionID: String, decision: String): Boolean =
        reply(
            RemoteMethod.PermissionReply,
            OperationKind.PermissionReply,
            JsonValue.obj("requestID" to JsonValue.of(permissionID), "reply" to JsonValue.of(decision)),
        )

    suspend fun replyQuestion(requestID: String, answers: List<List<String>>, rejected: Boolean): Boolean {
        val payload = if (rejected) {
            JsonValue.obj("requestID" to JsonValue.of(requestID), "reply" to JsonValue.of("reject"))
        } else {
            JsonValue.obj(
                "requestID" to JsonValue.of(requestID),
                "reply" to JsonValue.of("answer"),
                "answers" to JsonValue.Arr(answers.map { group -> JsonValue.Arr(group.map { JsonValue.of(it) }) }),
            )
        }
        return command(RemoteMethod.QuestionReply, OperationKind.QuestionReply, payload)
    }

    suspend fun interrupt(executionID: String?): Boolean =
        if (executionID == null) false
        else command(RemoteMethod.SessionInterrupt, OperationKind.Interrupt, JsonValue.obj("executionID" to JsonValue.of(executionID)))

    suspend fun rename(title: String): Boolean =
        command(RemoteMethod.SessionRename, OperationKind.SessionRename, JsonValue.obj("title" to JsonValue.of(title)))


    suspend fun archive(archived: Boolean): Boolean =
        command(RemoteMethod.SessionArchive, OperationKind.SessionArchive, JsonValue.obj("archived" to JsonValue.of(archived)))

    suspend fun switchModel(providerID: String, modelID: String, variant: String? = null): Boolean {
        val modelFields = buildList<Pair<String, JsonValue>> {
            add("id" to JsonValue.of(modelID))
            add("modelID" to JsonValue.of(modelID))
            add("providerID" to JsonValue.of(providerID))
            if (!variant.isNullOrBlank()) add("variant" to JsonValue.of(variant))
        }
        val ok = command(
            RemoteMethod.SessionSwitchModel,
            OperationKind.SessionSwitchModel,
            JsonValue.obj("model" to JsonValue.obj(*modelFields.toTypedArray())),
        )
        if (ok) refreshSelection()
        return ok
    }

    suspend fun pin(pinned: Boolean): Boolean =
        command(RemoteMethod.SessionPin, OperationKind.SessionPin, JsonValue.obj("pinned" to JsonValue.of(pinned)))

    suspend fun switchAgent(agent: String): Boolean {
        val ok = command(
            RemoteMethod.SessionSwitchAgent,
            OperationKind.SessionSwitchAgent,
            JsonValue.obj("agent" to JsonValue.of(agent)),
        )
        if (ok) refreshSelection()
        return ok
    }

    suspend fun loadDiff() {
        diffLoading = true
        diffError = null
        try {
            diff = client.request(RemoteMethod.SessionDiff, sessionID = summary.id, timeoutMs = 25_000L)
        } catch (failure: Throwable) {
            Log.w("MiaoRemote", "loadDiff failed (${summary.id}): ${failure::class.simpleName}: ${failure.message}")
            diffError = userMessage(failure)
        } finally {
            diffLoading = false
        }
    }

    fun clientAccess(): HostClient = client

    fun pendingPermissions(): List<JsonValue> = pending["permissions"]?.array ?: emptyList()
    fun pendingQuestions(): List<InteractiveQuestion> =
        (pending["questions"]?.array ?: emptyList())
            .mapNotNull { InteractiveQuestion.parseRemote(it) }
            .filterNot { answeredQuestionIDs.contains(it.requestID.trim()) }

    fun pendingApprovals(): List<JsonValue> =
        (pending["permissions"]?.array ?: emptyList()) + (pending["questions"]?.array ?: emptyList())

    companion object {
        private val lanProbeClient: OkHttpClient by lazy {
            OkHttpClient.Builder()
                .connectTimeout(2, TimeUnit.SECONDS)
                .readTimeout(2, TimeUnit.SECONDS)
                .build()
        }
        private val lanUploadClient: OkHttpClient by lazy {
            OkHttpClient.Builder()
                .connectTimeout(8, TimeUnit.SECONDS)
                .writeTimeout(25, TimeUnit.SECONDS)
                .readTimeout(25, TimeUnit.SECONDS)
                .build()
        }
    }
}

data class QueuedPrompt(
    val id: String,
    val text: String,
    val at: Long,
)

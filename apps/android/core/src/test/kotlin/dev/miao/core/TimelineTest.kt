package dev.miao.core

import java.util.UUID
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFailsWith
import kotlin.test.assertFalse
import kotlin.test.assertNotNull
import kotlin.test.assertNull
import kotlin.test.assertTrue
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.runBlocking

class SessionTimelineTest {
    private val sessionID = "session-identifier-0001"

    private fun event(type: String, sequence: Long, data: List<Pair<String, JsonValue>>, id: String = "message-" + sequence): JsonValue =
        JsonValue.obj(
            "durable" to JsonValue.obj(
                "seq" to JsonValue.of(sequence),
                "aggregateID" to JsonValue.of(sessionID),
                "version" to JsonValue.of(1),
                "id" to JsonValue.of(id),
            ),
            "type" to JsonValue.of(type),
            "data" to JsonValue.obj(*(data + ("sessionID" to JsonValue.of(sessionID)) + ("timestamp" to JsonValue.of(1_700_000_000_000))).toTypedArray()),
        )

    private fun page(events: List<JsonValue>, hasMore: Boolean = false): JsonValue =
        JsonValue.obj("data" to JsonValue.Arr(events), "hasMore" to JsonValue.of(hasMore), "cursor" to JsonValue.obj("next" to JsonValue.of("next")))

    @Test
    fun reducesPromptStepAndText() {
        val timeline = SessionTimeline()
            .apply(
                page(
                    listOf(
                        event("session.next.created", 1, listOf("info" to JsonValue.obj("title" to JsonValue.of("Plan the trip")))),
                        event("session.next.prompted", 2, listOf("messageID" to JsonValue.of("user-1"), "prompt" to JsonValue.obj("text" to JsonValue.of("hello")))),
                        event("session.next.step.started", 3, listOf("assistantMessageID" to JsonValue.of("assistant-1"), "agent" to JsonValue.of("build"), "model" to JsonValue.obj("id" to JsonValue.of("m")))),
                        event("session.next.text.started", 4, listOf("assistantMessageID" to JsonValue.of("assistant-1"), "textID" to JsonValue.of("text-1"))),
                        event("session.next.text.ended", 5, listOf("assistantMessageID" to JsonValue.of("assistant-1"), "textID" to JsonValue.of("text-1"), "text" to JsonValue.of("hello back"))),
                        event("session.next.step.ended", 6, listOf("assistantMessageID" to JsonValue.of("assistant-1"), "finish" to JsonValue.of("stop"))),
                    ),
                ),
                sessionID,
            )
        assertEquals(6, timeline.cursor)
        assertEquals("Plan the trip", timeline.title)
        assertEquals(listOf("user", "assistant"), timeline.messages.map { it["type"]?.string })
        val assistant = timeline.messages.last()
        assertEquals("hello back", assistant["content"]?.array?.single()?.get("text")?.string)
        assertNotNull(assistant["time"]?.get("completed"))
    }

    @Test
    fun toolLifecycleUpdatesOnePart() {
        val timeline = SessionTimeline().apply(
            page(
                listOf(
                    event("session.next.step.started", 1, listOf("assistantMessageID" to JsonValue.of("assistant-1"))),
                    event("session.next.tool.input.started", 2, listOf("assistantMessageID" to JsonValue.of("assistant-1"), "callID" to JsonValue.of("call-1"), "name" to JsonValue.of("bash"))),
                    event("session.next.tool.input.ended", 3, listOf("assistantMessageID" to JsonValue.of("assistant-1"), "callID" to JsonValue.of("call-1"), "text" to JsonValue.of("{\"command\":\"ls\"}"))),
                    event("session.next.tool.called", 4, listOf("assistantMessageID" to JsonValue.of("assistant-1"), "callID" to JsonValue.of("call-1"), "input" to JsonValue.obj("command" to JsonValue.of("ls")), "provider" to JsonValue.obj("executed" to JsonValue.of(true)))),
                    event("session.next.tool.success", 5, listOf("assistantMessageID" to JsonValue.of("assistant-1"), "callID" to JsonValue.of("call-1"), "structured" to JsonValue.obj("exit" to JsonValue.of(0)), "content" to JsonValue.Arr(listOf(JsonValue.obj("text" to JsonValue.of("a.txt")))))),
                ),
            ),
            sessionID,
        )
        val part = timeline.messages.last()["content"]?.array?.single() ?: throw AssertionError("missing part")
        assertEquals("tool", part["type"]?.string)
        assertEquals("bash", part["name"]?.string)
        assertEquals("completed", part["state"]?.get("status")?.string)
        assertEquals(0L, part["state"]?.get("structured")?.get("exit")?.long)
        assertEquals(true, part["provider"]?.get("executed")?.bool)
    }

    @Test
    fun rejectsStaleDuplicatesAndUnknownEvents() {
        val base = SessionTimeline().apply(
            page(listOf(event("session.next.prompted", 1, listOf("messageID" to JsonValue.of("user-1"))))),
            sessionID,
        )
        assertFailsWith<ProtocolIncompatibleException> {
            base.apply(page(listOf(event("session.next.prompted", 1, listOf("messageID" to JsonValue.of("user-1"))))), sessionID)
        }
        assertFailsWith<ProtocolIncompatibleException> {
            base.apply(page(listOf(event("session.next.unknown", 2, emptyList()))), sessionID)
        }
        assertFailsWith<ProtocolIncompatibleException> {
            base.apply(page(listOf(event("session.next.prompted", 2, listOf("messageID" to JsonValue.of("user-1"))))), sessionID)
        }
    }

    @Test
    fun rejectsPagesForOtherAggregatesAndMissingFlags() {
        val wrong = JsonValue.obj(
            "durable" to JsonValue.obj("seq" to JsonValue.of(1), "aggregateID" to JsonValue.of("other-session-0001"), "version" to JsonValue.of(1)),
            "type" to JsonValue.of("session.next.prompted"),
            "data" to JsonValue.obj("sessionID" to JsonValue.of("other-session-0001")),
        )
        assertFailsWith<ProtocolIncompatibleException> { SessionTimeline().apply(page(listOf(wrong)), sessionID) }
        assertFailsWith<ProtocolIncompatibleException> {
            SessionTimeline().apply(JsonValue.obj("data" to JsonValue.Arr(emptyList())), sessionID)
        }
    }

    @Test
    fun roundTripsThroughCheckpointJson() {
        val timeline = SessionTimeline().apply(
            page(listOf(event("session.next.prompted", 1, listOf("messageID" to JsonValue.of("user-1"))))),
            sessionID,
        )
        val restored = SessionTimeline.fromJson(CanonicalJson.parse(CanonicalJson.encode(timeline.toJson())))
        assertEquals(timeline, restored)
    }

    @Test
    fun rendersTimelineUserAssistantToolAndLiveScreenMessages() {
        val timeline = SessionTimeline().apply(
            page(
                listOf(
                    event("session.next.prompted", 1, listOf("messageID" to JsonValue.of("user-1"), "prompt" to JsonValue.obj("text" to JsonValue.of("查看最新审查")))),
                    event("session.next.step.started", 2, listOf("assistantMessageID" to JsonValue.of("assistant-1"), "agent" to JsonValue.of("agy"), "model" to JsonValue.of("antigravity"))),
                    event("session.next.reasoning.started", 3, listOf("assistantMessageID" to JsonValue.of("assistant-1"), "reasoningID" to JsonValue.of("r-1"))),
                    event("session.next.reasoning.ended", 4, listOf("assistantMessageID" to JsonValue.of("assistant-1"), "reasoningID" to JsonValue.of("r-1"), "text" to JsonValue.of("正在检查 PR 状态"))),
                    event("session.next.tool.input.started", 5, listOf("assistantMessageID" to JsonValue.of("assistant-1"), "callID" to JsonValue.of("c-1"), "name" to JsonValue.of("bash"))),
                    event("session.next.tool.called", 6, listOf("assistantMessageID" to JsonValue.of("assistant-1"), "callID" to JsonValue.of("c-1"), "input" to JsonValue.obj("command" to JsonValue.of("git status")))),
                    event("session.next.tool.success", 7, listOf("assistantMessageID" to JsonValue.of("assistant-1"), "callID" to JsonValue.of("c-1"), "content" to JsonValue.Arr(listOf(JsonValue.obj("text" to JsonValue.of("clean")))))),
                    event("session.next.text.started", 8, listOf("assistantMessageID" to JsonValue.of("assistant-1"), "textID" to JsonValue.of("t-1"))),
                    event("session.next.text.ended", 9, listOf("assistantMessageID" to JsonValue.of("assistant-1"), "textID" to JsonValue.of("t-1"), "text" to JsonValue.of("三个 PR 全部通过。"))),
                    event("session.next.step.ended", 10, listOf("assistantMessageID" to JsonValue.of("assistant-1"), "finish" to JsonValue.of("stop"))),
                ),
            ),
            sessionID,
        )

        val rendered = timeline.messages.mapNotNull { SessionMessageDisplay.parse(it) }
        assertEquals(2, rendered.size)
        assertTrue(rendered[0].isUser)
        assertEquals("查看最新审查", rendered[0].text)
        assertFalse(rendered[1].isUser)
        assertEquals("三个 PR 全部通过。", rendered[1].text)
        assertEquals(listOf("正在检查 PR 状态"), rendered[1].reasoning)
        assertEquals(1, rendered[1].tools.size)
        assertEquals("bash", rendered[1].tools[0].name)
        assertEquals("clean", rendered[1].tools[0].detail)
        assertEquals("completed", rendered[1].tools[0].status)
        assertNull(rendered[1].modelLabel)

        val idleScreen = mapOf(
            "id" to JsonValue.of("mtty_screen_pane69"),
            "type" to JsonValue.of("assistant"),
            "model" to JsonValue.of("terminal"),
            "time" to JsonValue.obj("created" to JsonValue.of(1)),
            "content" to JsonValue.Arr(
                listOf(
                    JsonValue.obj("id" to JsonValue.of("screen"), "type" to JsonValue.of("text"), "text" to JsonValue.of("")),
                    JsonValue.obj("id" to JsonValue.of("activity"), "type" to JsonValue.of("reasoning"), "text" to JsonValue.of("")),
                ),
            ),
        )
        assertNull(SessionMessageDisplay.parse(idleScreen))

        val activeScreen = idleScreen.toMutableMap().apply {
            this["content"] = JsonValue.Arr(
                listOf(
                    JsonValue.obj("id" to JsonValue.of("screen"), "type" to JsonValue.of("text"), "text" to JsonValue.of("")),
                    JsonValue.obj("id" to JsonValue.of("activity"), "type" to JsonValue.of("reasoning"), "text" to JsonValue.of("Running tests...")),
                ),
            )
        }
        val activeRendered = SessionMessageDisplay.parse(activeScreen)
        assertNotNull(activeRendered)
        assertTrue(activeRendered.isLiveOnly)
        assertEquals("Running tests...", activeRendered.liveActivity)
    }

    @Test
    fun prependEarlierKeepsLatestCursorAndDeduplicates() {
        val tail = SessionTimeline().apply(
            page(
                listOf(
                    event("session.next.prompted", 20, listOf("messageID" to JsonValue.of("user-2"), "prompt" to JsonValue.obj("text" to JsonValue.of("latest question")))),
                    event("session.next.step.started", 21, listOf("assistantMessageID" to JsonValue.of("assistant-2"))),
                    event("session.next.text.started", 22, listOf("assistantMessageID" to JsonValue.of("assistant-2"), "textID" to JsonValue.of("t-2"))),
                    event("session.next.text.ended", 23, listOf("assistantMessageID" to JsonValue.of("assistant-2"), "textID" to JsonValue.of("t-2"), "text" to JsonValue.of("latest answer"))),
                    event("session.next.step.ended", 24, listOf("assistantMessageID" to JsonValue.of("assistant-2"), "finish" to JsonValue.of("stop"))),
                ),
            ),
            sessionID,
        )
        assertEquals(24L, tail.cursor)

        val merged = tail.prependEarlier(
            page(
                listOf(
                    event("session.next.created", 1, listOf("info" to JsonValue.obj("title" to JsonValue.of("Recovered Title")))),
                    event("session.next.prompted", 2, listOf("messageID" to JsonValue.of("user-1"), "prompt" to JsonValue.obj("text" to JsonValue.of("earlier question")))),
                    event("session.next.prompted", 20, listOf("messageID" to JsonValue.of("user-2"), "prompt" to JsonValue.obj("text" to JsonValue.of("duplicate")))),
                ),
            ),
            sessionID,
        )
        assertEquals(24L, merged.cursor)
        assertEquals("Recovered Title", merged.title)
        assertEquals(listOf("user-1", "user-2", "assistant-2"), merged.messages.map { it["id"]?.string })

        val bounded = tail.withHistoryBounds(hasEarlier = true, earliestSeq = 20L)
        val restored = SessionTimeline.fromJson(CanonicalJson.parse(CanonicalJson.encode(bounded.toJson())))
        assertEquals(true, restored.hasEarlier)
        assertEquals(20L, restored.earliestSeq)

        val complete = merged.withHistoryBounds(hasEarlier = false, earliestSeq = null)
        val restoredComplete = SessionTimeline.fromJson(CanonicalJson.parse(CanonicalJson.encode(complete.toJson())))
        assertEquals(false, restoredComplete.hasEarlier)
        assertNull(restoredComplete.earliestSeq)

        val legacy = SessionTimeline.fromJson(
            JsonValue.obj(
                "messages" to JsonValue.Arr(emptyList()),
                "cursor" to JsonValue.of(42L),
                "title" to JsonValue.of("Legacy"),
            ),
        )
        assertEquals(42L, legacy.cursor)
        assertNull(legacy.hasEarlier)
        assertNull(legacy.earliestSeq)
    }

    @Test
    fun terminalScreenPreservesRawMonospacedTextAndFsDownloadMethodWire() {
        assertEquals("fs.download", RemoteMethod.FsDownload.wire)
        val rawSnapshot = "  ┌── mtty ──┐\n  │ # not md │\n  └──────────┘"
        val screenMessage = mapOf(
            "id" to JsonValue.of("mtty_screen_pane71"),
            "type" to JsonValue.of("assistant"),
            "model" to JsonValue.of("terminal"),
            "time" to JsonValue.obj("created" to JsonValue.of(1), "completed" to JsonValue.of(2)),
            "content" to JsonValue.Arr(
                listOf(
                    JsonValue.obj("id" to JsonValue.of("screen"), "type" to JsonValue.of("text"), "text" to JsonValue.of(rawSnapshot)),
                ),
            ),
        )
        val parsed = SessionMessageDisplay.parse(screenMessage)
        assertNotNull(parsed)
        assertTrue(parsed.isTerminalScreen)
        assertEquals(rawSnapshot, parsed.text)
    }

    @Test
    fun assistantDisplaySurfacesSnapshotGeneratedFiles() {
        val timeline = SessionTimeline().apply(
            page(
                listOf(
                    event("session.next.step.started", 1, listOf("assistantMessageID" to JsonValue.of("assistant-file"))),
                    event("session.next.text.started", 2, listOf("assistantMessageID" to JsonValue.of("assistant-file"), "textID" to JsonValue.of("t-1"))),
                    event("session.next.text.ended", 3, listOf("assistantMessageID" to JsonValue.of("assistant-file"), "textID" to JsonValue.of("t-1"), "text" to JsonValue.of("文件已生成：测试文档.md"))),
                    event(
                        "session.next.step.ended",
                        4,
                        listOf(
                            "assistantMessageID" to JsonValue.of("assistant-file"),
                            "finish" to JsonValue.of("stop"),
                            "files" to JsonValue.Arr(listOf(JsonValue.of("D:\\workspace\\测试文档.md"))),
                        ),
                    ),
                ),
            ),
            sessionID,
        )
        val rendered = SessionMessageDisplay.parse(timeline.messages.single())
        assertNotNull(rendered)
        assertEquals(listOf("D:\\workspace\\测试文档.md"), rendered.generatedFiles)
    }
}

class ConnectionCoordinatorTest {
    private class FakeConnection(private val ready: Boolean) : ClientConnection {
        val disconnected = kotlinx.coroutines.CompletableDeferred<Throwable>()

        override suspend fun synchronize() {
            if (!ready) throw ProtocolIncompatibleException()
        }

        override suspend fun close() {
            if (!disconnected.isCompleted) disconnected.complete(RemoteRPCException.Disconnected())
        }

        override suspend fun awaitDisconnect(): Throwable = disconnected.await()
    }

    @Test
    fun reachesReadyAndDrainsOnBackground() = runBlocking {
        val connection = FakeConnection(ready = true)
        val coordinator = ConnectionCoordinator(connect = { connection })
        val scene = UUID.randomUUID()
        coordinator.scene(scene, ClientScenePhase.ACTIVE)
        var state = coordinator.state.first { it == RemoteConnectionState.READY }
        assertEquals(RemoteConnectionState.READY, state)
        coordinator.scene(scene, ClientScenePhase.BACKGROUND)
        state = coordinator.state.first { it == RemoteConnectionState.QUIESCENT }
        assertEquals(RemoteConnectionState.QUIESCENT, state)
    }

    @Test
    fun protocolFailureBlocksInsteadOfRetrying() = runBlocking {
        val coordinator = ConnectionCoordinator(connect = { FakeConnection(ready = false) })
        coordinator.scene(UUID.randomUUID(), ClientScenePhase.ACTIVE)
        assertEquals(RemoteConnectionState.PROTOCOL_BLOCKED, coordinator.state.first { it == RemoteConnectionState.PROTOCOL_BLOCKED })
        assertTrue(coordinator.state.value == RemoteConnectionState.PROTOCOL_BLOCKED)
    }
}

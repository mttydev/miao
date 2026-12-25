package dev.miao.app.local

import dev.miao.core.HubChatGroupSync
import dev.miao.core.HubChatMessageSync
import dev.miao.core.HubChatSessionSync
import dev.miao.core.HubChatSyncResult
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertNull
import kotlin.test.assertTrue

class LocalChatSyncTest {
    @Test
    fun mergesRemoteSessionAndNormalizesIosUppercaseUuid() {
        val localSession = LocalSession(
            id = "550e8400-e29b-41d4-a716-446655440000",
            title = "Old title",
            messages = listOf(LocalMessage(id = "m1", role = LocalMessage.Role.User, text = "hi")),
            updated = 1000L,
            created = 1000L,
        )
        val remote = HubChatSyncResult(
            serverTime = 5000L,
            groups = listOf(
                HubChatGroupSync(
                    id = "11111111-2222-3333-4444-555555555555",
                    name = "工作",
                    createdAt = 2000L,
                    updatedAt = 2000L,
                ),
            ),
            sessions = listOf(
                HubChatSessionSync(
                    id = "550E8400-E29B-41D4-A716-446655440000",
                    title = "Updated from iOS",
                    groupId = "11111111-2222-3333-4444-555555555555",
                    createdAt = 1000L,
                    updatedAt = 3000L,
                    messages = listOf(
                        HubChatMessageSync(id = "m1", role = "user", text = "hi"),
                        HubChatMessageSync(id = "m2", role = "assistant", text = "hello from ios"),
                    ),
                ),
            ),
        )

        val result = LocalChatSyncEngine.merge(
            localGroups = emptyList(),
            localSessions = listOf(localSession),
            meta = LocalChatSyncMeta(accountKey = "https://hub.miao.biz|acc1"),
            remote = remote,
        )

        assertTrue(result.changed)
        assertEquals(1, result.groups.size)
        assertEquals("工作", result.groups.first().name)
        assertEquals(1, result.sessions.size)
        assertEquals("Updated from iOS", result.sessions.first().title)
        assertEquals(2, result.sessions.first().messages.size)
        assertEquals("11111111-2222-3333-4444-555555555555", result.sessions.first().groupID)
        assertEquals(5000L, result.meta.lastSyncedAt)
    }

    @Test
    fun tombstoneDeletesLocalSessionAndSkipsActiveStreamingSession() {
        val s1 = LocalSession(
            id = "aaaa",
            title = "To delete",
            messages = listOf(LocalMessage(role = LocalMessage.Role.User, text = "bye")),
            updated = 1000L,
        )
        val s2 = LocalSession(
            id = "bbbb",
            title = "Currently streaming",
            messages = listOf(LocalMessage(role = LocalMessage.Role.User, text = "wait")),
            updated = 1000L,
        )
        val remote = HubChatSyncResult(
            serverTime = 4000L,
            groups = emptyList(),
            sessions = listOf(
                HubChatSessionSync(id = "aaaa", title = "", createdAt = 1000L, updatedAt = 2000L, deletedAt = 2000L),
                HubChatSessionSync(id = "bbbb", title = "Stale remote", createdAt = 1000L, updatedAt = 3000L, messages = listOf(HubChatMessageSync(id = "m", role = "user", text = "old"))),
            ),
        )

        val result = LocalChatSyncEngine.merge(
            localGroups = emptyList(),
            localSessions = listOf(s1, s2),
            meta = LocalChatSyncMeta(),
            remote = remote,
            activeStreamingIDs = setOf("bbbb"),
        )

        assertEquals(1, result.sessions.size)
        assertEquals("bbbb", result.sessions.first().id)
        assertEquals("Currently streaming", result.sessions.first().title)
        assertEquals(2000L, result.meta.deletedSessions["aaaa"])
    }

    @Test
    fun stripsLargeInlineImagesOnlyWhenExceedingWireLimit() {
        val hugeImg = "A".repeat(200_000)
        val session = LocalSession(
            id = "sess-img",
            title = "With photo",
            messages = listOf(
                LocalMessage(role = LocalMessage.Role.User, text = "check this", images = listOf(hugeImg)),
            ),
            updated = 1000L,
        )
        val wire = LocalChatSyncEngine.toWireSession(session, maxBytes = 100_000)
        assertEquals("check this", wire.messages.first().text)
        assertTrue(wire.messages.first().images.isEmpty())
        assertNull(wire.deletedAt)
    }

    @Test
    fun archivedAtRoundTripsThroughPayloadAndMerge() {
        val archivedTs = 1_735_100_000_000L
        val session = LocalSession(
            id = "sess-arch-1",
            title = "Archived Chat",
            messages = listOf(LocalMessage(id = "m1", role = LocalMessage.Role.User, text = "hi")),
            updated = archivedTs,
            created = archivedTs - 1000L,
            lastInputAt = archivedTs - 500L,
            archivedAt = archivedTs,
        )
        val payload = LocalChatSyncEngine.toWireSession(session)
        assertEquals(archivedTs, payload.archivedAt)

        val merged = LocalChatSyncEngine.merge(
            localGroups = emptyList(),
            localSessions = emptyList(),
            meta = LocalChatSyncMeta(),
            remote = dev.miao.core.HubChatSyncResult(
                serverTime = archivedTs + 1000L,
                groups = emptyList(),
                sessions = listOf(payload),
            ),
            activeStreamingIDs = emptySet(),
        )
        assertEquals(1, merged.sessions.size)
        assertEquals(archivedTs, merged.sessions.first().archivedAt)
        assertTrue(merged.sessions.first().isArchived)
    }

    @Test
    fun fileBlobsSyncLegacyMarkdownAndRejectUnsafePaths() {
        val mdBytes = "# 上海速览\n\n欢迎来到上海".toByteArray(Charsets.UTF_8)
        val session = LocalSession(
            id = "sess-md-1",
            title = "给我一个md文件",
            messages = listOf(
                LocalMessage(id = "u1", role = LocalMessage.Role.User, text = "给我一个md文件"),
                LocalMessage(id = "t1", role = LocalMessage.Role.Tool, text = "已写入 上海速览.md（26 字节）", toolName = "write_file"),
                LocalMessage(id = "a1", role = LocalMessage.Role.Assistant, text = "已生成上海速览.md", files = emptyList()),
            ),
            updated = 5000L,
        )
        val wire = LocalChatSyncEngine.toWireSession(
            session = session,
            fileLoader = { rel -> if (rel == "上海速览.md") mdBytes else null },
        )
        val assistantWire = wire.messages.last()
        assertEquals(listOf("上海速览.md"), assistantWire.files)
        assertTrue(assistantWire.fileBlobs.containsKey("上海速览.md"))

        val written = mutableMapOf<String, ByteArray>()
        val maliciousWire = wire.copy(
            messages = wire.messages.dropLast(1) + assistantWire.copy(
                fileBlobs = assistantWire.fileBlobs + mapOf(
                    "../escape.md" to assistantWire.fileBlobs.getValue("上海速览.md"),
                    "/etc/passwd" to assistantWire.fileBlobs.getValue("上海速览.md"),
                ),
            ),
        )
        val merged = LocalChatSyncEngine.merge(
            localGroups = emptyList(),
            localSessions = listOf(session),
            meta = LocalChatSyncMeta(),
            remote = dev.miao.core.HubChatSyncResult(
                serverTime = 6000L,
                groups = emptyList(),
                sessions = listOf(maliciousWire),
            ),
            fileWriter = { rel, bytes ->
                written[rel] = bytes
                true
            },
        )
        assertTrue(merged.materializedFiles)
        assertEquals(setOf("上海速览.md"), written.keys)
        assertEquals("# 上海速览\n\n欢迎来到上海", written.getValue("上海速览.md").toString(Charsets.UTF_8))
        assertEquals(listOf("上海速览.md"), merged.sessions.first().messages.last().files)
    }

    @Test
    fun largeFilesSyncViaSha256FileRefs() {
        val pdfBytes = ByteArray(900_000) { (it % 251).toByte() }
        val sha = LocalChatSyncEngine.sha256Hex(pdfBytes)
        val session = LocalSession(
            id = "sess-pdf-1",
            title = "PDF export",
            messages = listOf(
                LocalMessage(id = "u1", role = LocalMessage.Role.User, text = "merge pdf"),
                LocalMessage(id = "a1", role = LocalMessage.Role.Assistant, text = "done", files = listOf("merged.pdf")),
            ),
            updated = 7000L,
        )
        val wire = LocalChatSyncEngine.toWireSession(
            session = session,
            fileLoader = { null },
            fileRefResolver = { rel -> if (rel == "merged.pdf") sha else null },
        )
        assertEquals(mapOf("merged.pdf" to sha), wire.messages.last().fileRefs)
        assertTrue(wire.messages.last().fileBlobs.isEmpty())

        val merged = LocalChatSyncEngine.merge(
            localGroups = emptyList(),
            localSessions = emptyList(),
            meta = LocalChatSyncMeta(),
            remote = dev.miao.core.HubChatSyncResult(
                serverTime = 8000L,
                groups = emptyList(),
                sessions = listOf(wire),
            ),
        )
        assertEquals(mapOf("merged.pdf" to sha), merged.pendingFileRefs)
    }

    @Test
    fun olderRemoteSessionDoesNotClobberNewerSessionImageWithSameFilename() {
        val olderSha = LocalChatSyncEngine.sha256Hex("old-image-v1".toByteArray())
        val newerSha = LocalChatSyncEngine.sha256Hex("new-image-v2".toByteArray())
        val newerSession = HubChatSessionSync(
            id = "sess-new",
            title = "Newer",
            createdAt = 2000L,
            updatedAt = 9000L,
            messages = listOf(
                HubChatMessageSync(
                    id = "m-new",
                    role = "assistant",
                    text = "generated v2",
                    files = listOf("cloud_sync_test.png"),
                    fileRefs = mapOf("cloud_sync_test.png" to newerSha),
                ),
            ),
        )
        val olderSession = HubChatSessionSync(
            id = "sess-old",
            title = "Older",
            createdAt = 1000L,
            updatedAt = 5000L,
            messages = listOf(
                HubChatMessageSync(
                    id = "m-old",
                    role = "assistant",
                    text = "generated v1",
                    files = listOf("cloud_sync_test.png"),
                    fileRefs = mapOf("cloud_sync_test.png" to olderSha),
                ),
            ),
        )
        // Even when the older session arrives AFTER the newer session in the sync payload,
        // the newer session's sha256 must win so disk files never revert to stale images.
        val merged = LocalChatSyncEngine.merge(
            localGroups = emptyList(),
            localSessions = emptyList(),
            meta = LocalChatSyncMeta(),
            remote = HubChatSyncResult(
                serverTime = 10_000L,
                groups = emptyList(),
                sessions = listOf(newerSession, olderSession),
            ),
        )
        assertEquals(mapOf("cloud_sync_test.png" to newerSha), merged.pendingFileRefs)
    }

    @Test
    fun syncMetaPersistsPendingFileRefsAcrossRestarts() {
        val sha = LocalChatSyncEngine.sha256Hex("big-file".toByteArray())
        val meta = LocalChatSyncMeta(
            accountKey = "https://hub.miao.biz|acc1",
            lastSyncedAt = 12_000L,
            pendingFileRefs = mapOf("report.pdf" to sha),
        )
        val roundTripped = LocalChatSyncMeta.fromJson(meta.toJson())
        assertEquals(mapOf("report.pdf" to sha), roundTripped.pendingFileRefs)
    }
}

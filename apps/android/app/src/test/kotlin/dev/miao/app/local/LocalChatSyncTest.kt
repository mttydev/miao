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
        val payload = LocalChatSyncEngine.buildSessionPayload(session)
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
            streamingSessionIDs = emptySet(),
        )
        assertEquals(1, merged.sessions.size)
        assertEquals(archivedTs, merged.sessions.first().archivedAt)
        assertTrue(merged.sessions.first().isArchived)
    }
}

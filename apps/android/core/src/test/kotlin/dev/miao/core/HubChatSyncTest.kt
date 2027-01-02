package dev.miao.core

import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertNull

class HubChatSyncTest {
    @Test
    fun chatSyncWireShapeNormalizesUuidsAndDecodesAliases() {
        val session = HubChatSessionSync(
            id = "550E8400-E29B-41D4-A716-446655440000",
            title = "跨设备同步测试",
            groupId = "11111111-2222-3333-4444-555555555555",
            createdAt = 1000L,
            updatedAt = 3000L,
            lastInputAt = 2500L,
            messages = listOf(
                HubChatMessageSync(id = "AAAA-BBBB", role = "user", text = "你好"),
            ),
        )
        val encoded = CanonicalJson.encodeBytes(session.toJson())
        val decoded = HubChatSessionSync.fromJson(CanonicalJson.parse(encoded))
        assertEquals("550e8400-e29b-41d4-a716-446655440000", decoded?.id)
        assertEquals("11111111-2222-3333-4444-555555555555", decoded?.groupId)
        assertEquals("aaaa-bbbb", decoded?.messages?.firstOrNull()?.id)
        assertNull(decoded?.deletedAt)

        val rawResponse = """
        {
          "serverTime": 9000,
          "groups": [{"id":"11111111-2222-3333-4444-555555555555","name":"工作","createdAt":1000,"updatedAt":2000}],
          "sessions": [{"id":"550E8400-E29B-41D4-A716-446655440000","title":"来自 iOS","groupID":"11111111-2222-3333-4444-555555555555","createdAt":1000,"updatedAt":4000,"messages":[{"id":"m1","role":"user","text":"hi"}]}]
        }
        """.trimIndent().toByteArray(Charsets.UTF_8)
        val result = HubChatSyncResult.fromJson(CanonicalJson.parse(rawResponse))
        assertEquals(9000L, result.serverTime)
        assertEquals(1, result.groups.size)
        assertEquals("工作", result.groups.first().name)
        assertEquals("550e8400-e29b-41d4-a716-446655440000", result.sessions.first().id)
        assertEquals("11111111-2222-3333-4444-555555555555", result.sessions.first().groupId)
    }

    @Test
    fun messageFileBlobsRoundTripAndOmitWhenEmpty() {
        val withBlobs = HubChatMessageSync(
            id = "m-blob",
            role = "assistant",
            text = "已生成文件",
            files = listOf("上海速览.md", "chart.svg"),
            fileBlobs = mapOf(
                "上海速览.md" to "IyDkuIrmtbc=",
                "chart.svg" to "PHN2Zz48L3N2Zz4=",
            ),
        )
        val encoded = CanonicalJson.encodeBytes(withBlobs.toJson())
        val decoded = HubChatMessageSync.fromJson(CanonicalJson.parse(encoded))
        assertEquals(withBlobs.fileBlobs, decoded?.fileBlobs)
        assertEquals(listOf("上海速览.md", "chart.svg"), decoded?.files)

        val emptyBlobs = HubChatMessageSync(id = "m-plain", role = "user", text = "hi")
        val plainJson = emptyBlobs.toJson()
        assertNull(plainJson["fileBlobs"])
        assertNull(plainJson["fileRefs"])
        assertEquals(emptyMap(), HubChatMessageSync.fromJson(plainJson)?.fileBlobs)
        assertEquals(emptyMap(), HubChatMessageSync.fromJson(plainJson)?.fileRefs)

        val sha = "a".repeat(64)
        val withRefs = HubChatMessageSync(
            id = "m-ref",
            role = "assistant",
            text = "PDF ready",
            files = listOf("report.pdf"),
            fileRefs = mapOf("report.pdf" to sha),
        )
        val refDecoded = HubChatMessageSync.fromJson(CanonicalJson.parse(CanonicalJson.encodeBytes(withRefs.toJson())))
        assertEquals(mapOf("report.pdf" to sha), refDecoded?.fileRefs)
    }

    @Test
    fun messageCreatedAtMsRoundTripAndOmitWhenAbsent() {
        val stamped = HubChatMessageSync(
            id = "m-time",
            role = "user",
            text = "几点了",
            createdAtMs = 1_720_000_000_000L,
        )
        val decoded = HubChatMessageSync.fromJson(CanonicalJson.parse(CanonicalJson.encodeBytes(stamped.toJson())))
        assertEquals(1_720_000_000_000L, decoded?.createdAtMs)

        val legacy = HubChatMessageSync.fromJson(
            CanonicalJson.parse("""{"id":"m-legacy","role":"user","text":"hi"}""".toByteArray()),
        )
        assertNull(legacy?.createdAtMs)

        val plain = HubChatMessageSync(id = "m-plain", role = "user", text = "hi")
        assertNull(plain.toJson()["createdAtMs"])
    }
}

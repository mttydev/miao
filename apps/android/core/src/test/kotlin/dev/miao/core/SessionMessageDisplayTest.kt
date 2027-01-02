package dev.miao.core

import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertNull

class SessionMessageDisplayTest {
    @Test
    fun parseCarriesMessageCreatedTimestamp() {
        val message = JsonValue.obj(
            "id" to JsonValue.of("m1"),
            "type" to JsonValue.of("user"),
            "text" to JsonValue.of("你好"),
            "time" to JsonValue.obj("created" to JsonValue.of(1_720_000_000_000L)),
        )
        assertEquals(1_720_000_000_000L, SessionMessageDisplay.parse(message.objectMap ?: emptyMap())?.createdAtMs)
    }

    @Test
    fun parseIgnoresMissingZeroAndNegativeTimestamps() {
        val zero = JsonValue.obj(
            "id" to JsonValue.of("m2"),
            "type" to JsonValue.of("user"),
            "text" to JsonValue.of("hi"),
            "time" to JsonValue.obj("created" to JsonValue.of(0L)),
        )
        assertNull(SessionMessageDisplay.parse(zero.objectMap ?: emptyMap())?.createdAtMs)

        val absent = JsonValue.obj(
            "id" to JsonValue.of("m3"),
            "type" to JsonValue.of("user"),
            "text" to JsonValue.of("hi"),
        )
        assertNull(SessionMessageDisplay.parse(absent.objectMap ?: emptyMap())?.createdAtMs)
    }
}

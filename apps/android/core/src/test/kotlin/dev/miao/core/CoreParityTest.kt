package dev.miao.core

import java.io.File
import java.util.UUID
import kotlin.io.path.createTempDirectory
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertTrue
import kotlinx.coroutines.runBlocking

class CoreParityTest {
    @Test
    fun dictationMergeAndPunctuationMatchIosRules() {
        assertEquals("hello world", DictationText.merge("hello", "world"))
        assertEquals("你好世界", DictationText.merge("你好", "世界"))
        assertEquals("你好，世界", DictationText.merge("你好，", "世界"))
        assertEquals("hello,world", DictationText.merge("hello,", "world"))
        assertEquals("测试，完成。\n好的！", DictationText.punctuate("测试逗号完成句号换行好的感叹号", chinese = true))
        assertEquals("测试逗号", DictationText.punctuate("测试逗号", chinese = false))
    }

    @Test
    fun hostCapabilitiesParsesLimitsAndFeatures() {
        val raw = JsonValue.obj(
            "protocolVersion" to JsonValue.of(2),
            "features" to JsonValue.Arr(listOf(JsonValue.of("attachments"), JsonValue.of("fs.list"), JsonValue.of("commands"))),
            "commands" to JsonValue.Arr(
                listOf(JsonValue.obj("name" to JsonValue.of("usage"), "description" to JsonValue.of("Show quota"))),
            ),
            "maxPromptCharacters" to JsonValue.of(120_000),
            "maxAttachmentBytes" to JsonValue.of(262_144),
            "maxUploadBytes" to JsonValue.of(104_857_600),
        )
        val caps = HostCapabilities.parse(raw)
        assertEquals(2, caps.protocolVersion)
        assertTrue(caps.supportsAttachments)
        assertTrue(caps.supportsCommands)
        assertTrue(caps.supportsFileSearch)
        assertEquals(120_000, caps.maxPromptCharacters)
        assertEquals(262_144, caps.maxAttachmentBytes)
        assertEquals(104_857_600L, caps.maxUploadBytes)
        assertEquals(listOf(HostCapabilities.Command("usage", "Show quota")), caps.commands)
    }

    @Test
    fun commandInspectionParsesUsageWindowsAndMetrics() {
        val raw = JsonValue.obj(
            "command" to JsonValue.of("/usage"),
            "title" to JsonValue.of("用量限额"),
            "windows" to JsonValue.Arr(
                listOf(
                    JsonValue.obj(
                        "label" to JsonValue.of("Gemini Pro"),
                        "remainingPercent" to JsonValue.Number("15.0"),
                        "resetText" to JsonValue.of("2h 10m"),
                    ),
                    JsonValue.obj(
                        "label" to JsonValue.of("Claude"),
                        "remainingPercent" to JsonValue.Number("4.0"),
                    ),
                ),
            ),
            "metrics" to JsonValue.Arr(
                listOf(JsonValue.obj("label" to JsonValue.of("Account"), "value" to JsonValue.of("pro"))),
            ),
        )
        val parsed = CommandInspectionResult.parse(raw, "/usage")
        assertEquals("用量限额", parsed.title)
        assertEquals(2, parsed.windows.size)
        assertTrue(parsed.windows[0].isWarning)
        assertFalse(parsed.windows[0].isCritical)
        assertTrue(parsed.windows[1].isCritical)
        assertEquals(1, parsed.metrics.size)
    }

    @Test
    fun sessionSelectionParsesTerminalRuntimeAndModels() {
        val raw = JsonValue.obj(
            "runtime" to JsonValue.obj(
                "id" to JsonValue.of("agy"),
                "kind" to JsonValue.of("cli"),
                "label" to JsonValue.of("Antigravity CLI"),
                "canSwitchModel" to JsonValue.of(true),
                "canSwitchAgent" to JsonValue.of(false),
            ),
            "current" to JsonValue.obj(
                "model" to JsonValue.obj("providerID" to JsonValue.of("google"), "modelID" to JsonValue.of("gemini-2.5-pro")),
            ),
            "models" to JsonValue.Arr(
                listOf(JsonValue.obj("providerID" to JsonValue.of("google"), "id" to JsonValue.of("gemini-2.5-pro"), "name" to JsonValue.of("Gemini 2.5 Pro"))),
            ),
        )
        val selection = SessionSelection.parse(raw, isTerminalSession = true)
        assertEquals("agy", selection.runtime?.id)
        assertTrue(selection.runtime?.canSwitchModel == true)
        assertFalse(selection.runtime?.canSwitchAgent == true)
        assertEquals("gemini-2.5-pro", selection.currentModelID)
        assertEquals(1, selection.models.size)
    }

    @Test
    fun lanUploadFiltersVirtualBridgeAddressesAndClampsChunkSize() {
        val candidates = LanUpload.selectCandidates(
            listOf(
                "http://172.17.0.1:4123/upload/abc",
                "http://169.254.10.2:4123/upload/abc",
                "http://127.0.0.1:4123/upload/abc",
                "http://192.168.1.42:4123/upload/abc",
                "https://10.0.0.8:8443/upload/abc",
            ),
        )
        assertEquals(2, candidates.size)
        assertEquals("http://192.168.1.42:4123/health", candidates[0].healthUrl)
        assertEquals("https://10.0.0.8:8443/health", candidates[1].healthUrl)
        assertEquals(LanUpload.MAX_RELAY_CHUNK_BYTES, LanUpload.clampRelayChunkSize(256 * 1024))
        assertEquals(8 * 1024, LanUpload.clampRelayChunkSize(1024))
    }

    @Test
    fun checkpointStoreCompactsFinishedOperationsAndSupportsTerminalCursorReset() {
        runBlocking {
            val dir: File = createTempDirectory("miao-compact").toFile()
            val scope = AuthorizationScope("dev1", "grant1", "host1")
            val address = SessionAddress("host1", "rt1", "sess1")
            val store = CheckpointStore(dir, scope)
            for (i in 0 until 1030) {
                val op = PendingOperation(
                    id = UUID.randomUUID(),
                    scope = scope,
                    target = OperationTarget.of(address),
                    kind = OperationKind.Prompt,
                    payload = "{\"i\":$i}".toByteArray(),
                    createdAt = 1_700_000_000_000L + i,
                )
                store.prepare(op)
                store.resolve(op.id, OperationStatus.Completed)
            }
            assertTrue(store.snapshot().operations.size in 512..525)

            store.save(SessionCheckpoint(address, "{}".toByteArray(), cursor = 50, updatedAt = 1))
            store.save(SessionCheckpoint(address, "{}".toByteArray(), cursor = 2, updatedAt = 2), allowReset = true)
            assertEquals(2L, store.snapshot().sessions.single().cursor)
        }
    }
}

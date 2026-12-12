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

        val legacyTerminal = SessionSelection.parse(JsonValue.obj(), isTerminalSession = true)
        assertEquals("terminal", legacyTerminal.effectiveRuntimeID)
        assertEquals("当前在 mtty 终端内", legacyTerminal.statusTitle)
        assertFalse(legacyTerminal.runtime?.canSwitchModel == true)
    }

    @Test
    fun hostCapabilitiesParsesTopLevelBooleanFlagsAndCapabilitiesArray() {
        val raw = JsonValue.obj(
            "protocol" to JsonValue.of(2),
            "sessionCommands" to JsonValue.of(true),
            "capabilities" to JsonValue.Arr(listOf(JsonValue.of("file-search"))),
            "commands" to JsonValue.Arr(listOf(JsonValue.of("/usage"))),
        )
        val caps = HostCapabilities.parse(raw)
        assertEquals(2, caps.protocolVersion)
        assertTrue(caps.supports("sessionCommands"))
        assertTrue(caps.supportsFileSearch)
        assertTrue(caps.supportsCommands)
        assertEquals("/usage", caps.commands.single().name)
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

    @Test
    fun `parses real agy selection payload with skip-permissions and variants`() {
        val raw = JsonValue.obj(
            "runtime" to JsonValue.obj(
                "id" to JsonValue.of("agy"),
                "name" to JsonValue.of("Antigravity (agy)"),
                "kind" to JsonValue.of("terminal"),
                "modeLabel" to JsonValue.of("执行模式"),
                "modeDescription" to JsonValue.of("skip-permissions：免确认模式"),
            ),
            "current" to JsonValue.obj(
                "agent" to JsonValue.of("skip-permissions"),
                "providerID" to JsonValue.of("Gemini"),
                "modelID" to JsonValue.of("gemini-4-neon"),
                "modelName" to JsonValue.of("Gemini 4 Neon"),
                "variant" to JsonValue.of("high"),
            ),
            "agents" to JsonValue.Arr(
                listOf(
                    JsonValue.obj(
                        "id" to JsonValue.of("skip-permissions"),
                        "label" to JsonValue.of("skip-permissions · 跳过权限确认"),
                        "description" to JsonValue.of("自动放行全部权限"),
                    ),
                    JsonValue.obj("id" to JsonValue.of("auto"), "label" to JsonValue.of("auto · 自动模式")),
                ),
            ),
            "models" to JsonValue.Arr(
                listOf(
                    JsonValue.obj(
                        "id" to JsonValue.of("gemini-4-neon"),
                        "providerID" to JsonValue.of("Gemini"),
                        "name" to JsonValue.of("Gemini 4 Neon"),
                        "variants" to JsonValue.Arr(
                            listOf(
                                JsonValue.obj("id" to JsonValue.of("low")),
                                JsonValue.obj("id" to JsonValue.of("high")),
                            ),
                        ),
                    ),
                ),
            ),
        )
        val sel = SessionSelection.parse(raw, isTerminalSession = true)
        assertEquals("agy", sel.effectiveRuntimeID)
        assertEquals("当前在 agy 中", sel.statusTitle)
        assertEquals("Gemini 4 Neon · high", sel.statusHint)
        assertEquals("Gemini 4 Neon · high", sel.modelPillLabel)
        assertEquals("skip-permissions", sel.currentAgent)
        assertEquals("Gemini", sel.currentProviderID)
        assertEquals("gemini-4-neon", sel.currentModelID)
        assertEquals("high", sel.currentVariant)
        assertEquals(2, sel.agents.size)
        assertEquals("跳过权限 (skip)", sel.agents[0].displayLabel)
        assertEquals(listOf("low", "high"), sel.models[0].variants)
    }
}

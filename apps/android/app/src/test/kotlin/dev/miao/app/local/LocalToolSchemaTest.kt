package dev.miao.app.local

import dev.miao.core.JsonValue
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertNotNull
import kotlin.test.assertTrue

class LocalToolSchemaTest {
    private fun assertValidSchema(node: JsonValue, path: String) {
        val obj = node as? JsonValue.Obj ?: error("$path must be a JSON Schema object, got $node")
        val type = obj["type"]?.string
        assertNotNull(type, "$path missing string 'type'")
        if (type == "object") {
            val props = obj["properties"] as? JsonValue.Obj
            if (props != null) {
                for ((propName, propSchema) in props.entries) {
                    assertValidSchema(propSchema, "$path.properties.$propName")
                }
            }
        }
        if (type == "array") {
            val items = obj["items"]
            assertNotNull(items, "$path array missing 'items'")
            assertValidSchema(items, "$path.items")
        }
    }

    @Test
    fun allBuiltinToolSchemasAreValidJsonSchema() {
        val tools = LocalAgent.builtinToolDefinitions()
        assertTrue(tools.isNotEmpty())
        val names = mutableSetOf<String>()
        tools.forEachIndexed { idx, tool ->
            val fn = tool["function"] as? JsonValue.Obj ?: error("tools[$idx] missing function")
            val name = fn["name"]?.string ?: "tool_$idx"
            names += name
            val params = fn["parameters"] ?: error("tools[$idx] ($name) missing parameters")
            assertValidSchema(params, "tools[$idx]($name).parameters")
        }
        assertTrue("render_image" in names, "builtinToolDefinitions missing render_image")
        assertTrue("generate_image" in names, "builtinToolDefinitions missing generate_image")
    }

    @Test
    fun svgFileIsClassifiedAsSvgAndNotRasterImage() {
        val svg = dev.miao.app.RemoteDownloadedFile(
            remotePath = "/tmp/test_image.svg",
            localFile = java.io.File("/tmp/test_image.svg"),
            name = "test_image.svg",
            size = 1922L,
            mimeType = "image/svg+xml",
        )
        assertTrue(svg.isSvg)
        assertTrue(!svg.isImage)

        val png = svg.copy(name = "cat.png", mimeType = "image/png")
        assertTrue(!png.isSvg)
        assertTrue(png.isImage)
    }

    @Test
    fun localSessionArchivedAtJsonRoundTrip() {
        val session = LocalSession(
            id = "s-1",
            title = "Test",
            messages = listOf(LocalMessage(id = "m-1", role = LocalMessage.Role.User, text = "hello")),
            updated = 1000L,
            archivedAt = 2000L,
        )
        val decoded = LocalSession.fromJson(session.toJson())
        assertNotNull(decoded)
        assertEquals(2000L, decoded.archivedAt)
        assertTrue(decoded.isArchived)

        val active = session.copy(archivedAt = null)
        val decodedActive = LocalSession.fromJson(active.toJson())
        assertNotNull(decodedActive)
        assertEquals(null, decodedActive.archivedAt)
        assertTrue(!decodedActive.isArchived)
    }
}

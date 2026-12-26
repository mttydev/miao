package dev.miao.app

import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertTrue

class TaskNotifierTest {
    @Test
    fun formatPreviewStripsMarkdownAndTruncatesCleanly() {
        val raw = "## 总结\n**已完成** `build` 修复：\n```kotlin\nprintln(1)\n```\n全部测试通过。"
        assertEquals("总结 已完成 build 修复： [代码] 全部测试通过。", TaskNotificationFormatter.formatPreview(raw, "回复已完成"))
        assertEquals("回复已完成", TaskNotificationFormatter.formatPreview("   \n  ", "回复已完成"))
        val longText = "a".repeat(140)
        val formatted = TaskNotificationFormatter.formatPreview(longText, "回复已完成")
        assertEquals(100, formatted.length)
        assertTrue(formatted.endsWith("…"))
    }

    @Test
    fun formatRemoteTitleCombinesHostAndSession() {
        assertEquals("MacBook · fix-auth", TaskNotificationFormatter.formatRemoteTitle("MacBook", "fix-auth"))
        assertEquals("fix-auth", TaskNotificationFormatter.formatRemoteTitle("", "fix-auth"))
        assertEquals("Miao 远程任务", TaskNotificationFormatter.formatRemoteTitle("", ""))
    }

    @Test
    fun localPolicySuppressesOnlyWhenViewingSameSessionInForeground() {
        assertFalse(
            TaskNotificationPolicy.shouldNotifyLocal(
                enabled = true,
                isForeground = true,
                activeRemoteSessionId = null,
                activeLocalSessionId = "s1",
                targetLocalSessionId = "s1",
            ),
        )
        // Backgrounded -> always notify.
        assertTrue(
            TaskNotificationPolicy.shouldNotifyLocal(
                enabled = true,
                isForeground = false,
                activeRemoteSessionId = null,
                activeLocalSessionId = "s1",
                targetLocalSessionId = "s1",
            ),
        )
        // Foreground but viewing a different local chat or remote terminal -> notify.
        assertTrue(
            TaskNotificationPolicy.shouldNotifyLocal(
                enabled = true,
                isForeground = true,
                activeRemoteSessionId = null,
                activeLocalSessionId = "s2",
                targetLocalSessionId = "s1",
            ),
        )
        assertTrue(
            TaskNotificationPolicy.shouldNotifyLocal(
                enabled = true,
                isForeground = true,
                activeRemoteSessionId = "pane1",
                activeLocalSessionId = "s1",
                targetLocalSessionId = "s1",
            ),
        )
        // Disabled -> never notify.
        assertFalse(
            TaskNotificationPolicy.shouldNotifyLocal(
                enabled = false,
                isForeground = false,
                activeRemoteSessionId = null,
                activeLocalSessionId = null,
                targetLocalSessionId = "s1",
            ),
        )
    }

    @Test
    fun remotePolicySuppressesOnlyWhenViewingSameRemoteSessionInForeground() {
        assertFalse(
            TaskNotificationPolicy.shouldNotifyRemote(
                enabled = true,
                isForeground = true,
                activeRemoteHostId = "h1",
                activeRemoteSessionId = "p1",
                targetHostId = "h1",
                targetSessionId = "p1",
            ),
        )
        assertTrue(
            TaskNotificationPolicy.shouldNotifyRemote(
                enabled = true,
                isForeground = false,
                activeRemoteHostId = "h1",
                activeRemoteSessionId = "p1",
                targetHostId = "h1",
                targetSessionId = "p1",
            ),
        )
        assertTrue(
            TaskNotificationPolicy.shouldNotifyRemote(
                enabled = true,
                isForeground = true,
                activeRemoteHostId = "h1",
                activeRemoteSessionId = "p2",
                targetHostId = "h1",
                targetSessionId = "p1",
            ),
        )
    }
}

package dev.miao.app

import android.Manifest
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.os.Build
import androidx.core.app.NotificationCompat
import androidx.core.app.NotificationManagerCompat
import androidx.core.content.ContextCompat
import dev.miao.app.ui.ThemePrefs

enum class RemoteNoticeKind(val suffix: String) {
    COMPLETED("done"),
    APPROVAL("approval"),
    QUESTION("question"),
}

object TaskNotificationFormatter {
    private val codeFenceRegex = Regex("```[\\s\\S]*?```")
    private val headingRegex = Regex("(?m)^#{1,6}\\s+")
    private val markdownCharsRegex = Regex("[*_`>]")
    private val whitespaceRegex = Regex("\\s+")

    fun formatPreview(raw: String?, fallback: String): String {
        if (raw.isNullOrBlank()) return fallback
        val cleaned = raw
            .replace(codeFenceRegex, " [代码] ")
            .replace(headingRegex, "")
            .replace(markdownCharsRegex, "")
            .replace(whitespaceRegex, " ")
            .trim()
        if (cleaned.isEmpty()) return fallback
        return if (cleaned.length <= 100) cleaned else cleaned.take(99) + "…"
    }

    fun formatRemoteTitle(hostLabel: String, sessionTitle: String): String {
        val host = hostLabel.trim()
        val session = sessionTitle.trim()
        return when {
            host.isNotEmpty() && session.isNotEmpty() -> "$host · $session"
            session.isNotEmpty() -> session
            host.isNotEmpty() -> host
            else -> "Miao 远程任务"
        }
    }
}

object TaskNotificationPolicy {
    fun shouldNotifyLocal(
        enabled: Boolean,
        isForeground: Boolean,
        activeRemoteSessionId: String?,
        activeLocalSessionId: String?,
        targetLocalSessionId: String,
    ): Boolean {
        if (!enabled) return false
        if (isForeground && activeRemoteSessionId == null && activeLocalSessionId == targetLocalSessionId) {
            return false
        }
        return true
    }

    fun shouldNotifyRemote(
        enabled: Boolean,
        isForeground: Boolean,
        activeRemoteHostId: String?,
        activeRemoteSessionId: String?,
        targetHostId: String,
        targetSessionId: String,
    ): Boolean {
        if (!enabled) return false
        if (isForeground && activeRemoteHostId == targetHostId && activeRemoteSessionId == targetSessionId) {
            return false
        }
        return true
    }
}

object TaskNotifier {
    const val CHANNEL_ID = "miao_task_notifications"
    const val EXTRA_LOCAL_SESSION_ID = "miao_notify_local_session_id"
    const val EXTRA_REMOTE_HOST_ID = "miao_notify_remote_host_id"
    const val EXTRA_REMOTE_SESSION_ID = "miao_notify_remote_session_id"

    @Volatile private var appContext: Context? = null
    @Volatile var isAppForeground: Boolean = true
    @Volatile var activeLocalSessionId: String? = null
    @Volatile var activeRemoteHostId: String? = null
    @Volatile var activeRemoteSessionId: String? = null

    fun init(context: Context) {
        val app = context.applicationContext
        appContext = app
        ensureChannel(app)
    }

    fun ensureChannel(context: Context) {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.O) return
        val manager = context.getSystemService(NotificationManager::class.java) ?: return
        if (manager.getNotificationChannel(CHANNEL_ID) != null) return
        val channel = NotificationChannel(
            CHANNEL_ID,
            "任务完成通知",
            NotificationManager.IMPORTANCE_DEFAULT,
        ).apply {
            description = "AI 回复完成或远程电脑需要审批时推送提醒"
            enableVibration(true)
        }
        manager.createNotificationChannel(channel)
    }

    fun hasSystemPermission(context: Context): Boolean {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU) return true
        return ContextCompat.checkSelfPermission(
            context,
            Manifest.permission.POST_NOTIFICATIONS,
        ) == PackageManager.PERMISSION_GRANTED
    }

    fun notifyLocalCompleted(
        context: Context? = null,
        sessionId: String,
        title: String,
        preview: String?,
    ) {
        val ctx = context?.applicationContext ?: appContext ?: return
        if (!TaskNotificationPolicy.shouldNotifyLocal(
                enabled = ThemePrefs.taskNotifications,
                isForeground = isAppForeground,
                activeRemoteSessionId = activeRemoteSessionId,
                activeLocalSessionId = activeLocalSessionId,
                targetLocalSessionId = sessionId,
            )
        ) {
            return
        }
        if (!hasSystemPermission(ctx)) return
        ensureChannel(ctx)

        val cleanTitle = title.trim()
        val displayTitle = if (cleanTitle.isEmpty() || cleanTitle == "新对话") "Miao" else cleanTitle
        val body = TaskNotificationFormatter.formatPreview(preview, fallback = "回复已完成")
        val intent = Intent(ctx, MainActivity::class.java).apply {
            flags = Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_CLEAR_TOP
            putExtra(EXTRA_LOCAL_SESSION_ID, sessionId)
        }
        val notificationId = ("local:$sessionId").hashCode()
        post(ctx, notificationId, displayTitle, body, intent)
    }

    fun notifyRemoteEvent(
        hostId: String,
        hostLabel: String,
        sessionId: String,
        sessionTitle: String,
        kind: RemoteNoticeKind,
        preview: String? = null,
    ) {
        val ctx = appContext ?: return
        if (!TaskNotificationPolicy.shouldNotifyRemote(
                enabled = ThemePrefs.taskNotifications,
                isForeground = isAppForeground,
                activeRemoteHostId = activeRemoteHostId,
                activeRemoteSessionId = activeRemoteSessionId,
                targetHostId = hostId,
                targetSessionId = sessionId,
            )
        ) {
            return
        }
        if (!hasSystemPermission(ctx)) return
        ensureChannel(ctx)

        val title = TaskNotificationFormatter.formatRemoteTitle(hostLabel, sessionTitle)
        val body = when (kind) {
            RemoteNoticeKind.COMPLETED -> TaskNotificationFormatter.formatPreview(preview, fallback = "任务已完成")
            RemoteNoticeKind.APPROVAL -> "有待批准的操作，点击查看"
            RemoteNoticeKind.QUESTION -> "等待你的回复，点击查看"
        }
        val intent = Intent(ctx, MainActivity::class.java).apply {
            flags = Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_CLEAR_TOP
            putExtra(EXTRA_REMOTE_HOST_ID, hostId)
            putExtra(EXTRA_REMOTE_SESSION_ID, sessionId)
        }
        val notificationId = ("remote:$hostId:$sessionId:${kind.suffix}").hashCode()
        post(ctx, notificationId, title, body, intent)
    }

    private fun post(
        ctx: Context,
        notificationId: Int,
        title: String,
        body: String,
        intent: Intent,
    ) {
        val pendingIntent = PendingIntent.getActivity(
            ctx,
            notificationId,
            intent,
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
        )
        val notification = NotificationCompat.Builder(ctx, CHANNEL_ID)
            .setSmallIcon(R.mipmap.ic_launcher)
            .setContentTitle(title)
            .setContentText(body)
            .setStyle(NotificationCompat.BigTextStyle().bigText(body))
            .setAutoCancel(true)
            .setPriority(NotificationCompat.PRIORITY_DEFAULT)
            .setContentIntent(pendingIntent)
            .build()
        try {
            NotificationManagerCompat.from(ctx).notify(notificationId, notification)
        } catch (_: SecurityException) {
            // Permission revoked concurrently; ignore safely.
        }
    }
}

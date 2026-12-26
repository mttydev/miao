package dev.miao.app

import android.Manifest
import android.content.Context
import android.content.Intent
import android.graphics.Color
import android.os.Build
import android.os.Bundle
import android.view.WindowManager
import androidx.activity.ComponentActivity
import androidx.activity.SystemBarStyle
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.compose.LocalLifecycleOwner
import dev.miao.app.ui.AppearanceMode
import dev.miao.app.ui.MiaoRoot
import dev.miao.app.ui.MiaoTheme
import dev.miao.app.ui.ThemePrefs
import dev.miao.core.ClientScenePhase

class MainActivity : ComponentActivity() {
    private val model: AppModel by lazy { AppModel(applicationContext) }
    private val notificationPermissionLauncher =
        registerForActivityResult(ActivityResultContracts.RequestPermission()) { granted ->
            if (!granted) {
                ThemePrefs.setTaskNotifications(applicationContext, false)
            }
        }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        ThemePrefs.load(applicationContext)
        TaskNotifier.init(applicationContext)
        requestNotificationPermissionOnceIfNeeded()
        setContent {
            val isDark = when (ThemePrefs.appearance) {
                AppearanceMode.SYSTEM -> isSystemInDarkTheme()
                AppearanceMode.LIGHT -> false
                AppearanceMode.DARK -> true
            }
            LaunchedEffect(isDark) {
                enableEdgeToEdge(
                    statusBarStyle = if (isDark) SystemBarStyle.dark(Color.TRANSPARENT) else SystemBarStyle.light(Color.TRANSPARENT, Color.TRANSPARENT),
                    navigationBarStyle = if (isDark) SystemBarStyle.dark(Color.TRANSPARENT) else SystemBarStyle.light(Color.TRANSPARENT, Color.TRANSPARENT),
                )
            }
            val keepAwake = ThemePrefs.keepAwake
            LaunchedEffect(keepAwake) {
                if (keepAwake) window.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
                else window.clearFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
            }
            MiaoTheme {
                val lifecycle = LocalLifecycleOwner.current.lifecycle
                DisposableEffect(lifecycle) {
                    val observer = LifecycleEventObserver { _, event ->
                        when (event) {
                            Lifecycle.Event.ON_START -> {
                                TaskNotifier.isAppForeground = true
                                model.scenePhase(ClientScenePhase.ACTIVE)
                            }
                            Lifecycle.Event.ON_STOP -> {
                                TaskNotifier.isAppForeground = false
                                model.scenePhase(ClientScenePhase.BACKGROUND)
                            }
                            else -> Unit
                        }
                    }
                    lifecycle.addObserver(observer)
                    onDispose { lifecycle.removeObserver(observer) }
                }
                LaunchedEffect(Unit) { model.load() }
                LaunchedEffect(Unit) { handleLink(intent) }
                MiaoRoot(model)
            }
        }
    }

    private fun requestNotificationPermissionOnceIfNeeded() {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU) return
        if (!ThemePrefs.taskNotifications || TaskNotifier.hasSystemPermission(applicationContext)) return
        val prefs = getSharedPreferences("miao", Context.MODE_PRIVATE)
        if (prefs.getBoolean("ui_task_notifications_prompted", false)) return
        prefs.edit().putBoolean("ui_task_notifications_prompted", true).apply()
        notificationPermissionLauncher.launch(Manifest.permission.POST_NOTIFICATIONS)
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        handleLink(intent)
    }

    private fun handleLink(intent: Intent?) {
        if (intent == null) return
        val localSessionId = intent.getStringExtra(TaskNotifier.EXTRA_LOCAL_SESSION_ID)
        if (!localSessionId.isNullOrBlank()) {
            intent.removeExtra(TaskNotifier.EXTRA_LOCAL_SESSION_ID)
            model.incomingLocalSessionID = localSessionId
            return
        }
        val remoteHostId = intent.getStringExtra(TaskNotifier.EXTRA_REMOTE_HOST_ID)
        val remoteSessionId = intent.getStringExtra(TaskNotifier.EXTRA_REMOTE_SESSION_ID)
        if (!remoteHostId.isNullOrBlank() && !remoteSessionId.isNullOrBlank()) {
            intent.removeExtra(TaskNotifier.EXTRA_REMOTE_HOST_ID)
            intent.removeExtra(TaskNotifier.EXTRA_REMOTE_SESSION_ID)
            model.incomingRemoteSession = remoteHostId to remoteSessionId
            return
        }
        val uri = intent.data ?: return
        val raw = uri.toString()
        when {
            raw.startsWith("miao://pair") -> {
                intent.data = null
                model.incomingPairLink = raw
            }
            raw.startsWith("miao://auth") -> {
                intent.data = null
                val code = uri.getQueryParameter("code")
                val error = uri.getQueryParameter("error_description") ?: uri.getQueryParameter("error")
                when {
                    !code.isNullOrBlank() -> {
                        ThemePrefs.setRemoteEnabled(applicationContext, true)
                        model.completeOAuthSignIn(code)
                    }
                    !error.isNullOrBlank() -> model.failOAuthSignIn(error)
                }
            }
        }
    }
}

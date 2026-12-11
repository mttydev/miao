package dev.miao.app.ui

import android.content.Context
import android.os.Build
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.dynamicDarkColorScheme
import androidx.compose.material3.dynamicLightColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext

val MiaoBlue = Color(0xFF007AFF)
val MiaoVermilion = Color(0xFFB4471F)

private val Light = lightColorScheme(
    primary = Color(0xFF18181B),
    secondary = Color(0xFFB4471F),
    tertiary = Color(0xFF3F6D7A),
)

private val Dark = darkColorScheme(
    primary = Color(0xFFF4F4F0),
    secondary = Color(0xFFE0763F),
    tertiary = Color(0xFF79AAB8),
)

enum class AppearanceMode(val key: String) {
    SYSTEM("system"),
    LIGHT("light"),
    DARK("dark"),
    ;

    companion object {
        fun fromKey(raw: String?): AppearanceMode = entries.firstOrNull { it.key == raw } ?: SYSTEM
    }
}

object ThemePrefs {
    private const val KEY_DYNAMIC = "ui_dynamic_color"
    private const val KEY_APPEARANCE = "ui_appearance_mode"

    var dynamic by mutableStateOf(true)
        private set
    var appearance by mutableStateOf(AppearanceMode.SYSTEM)
        private set

    fun load(context: Context) {
        val p = prefs(context)
        dynamic = p.getBoolean(KEY_DYNAMIC, true)
        appearance = AppearanceMode.fromKey(p.getString(KEY_APPEARANCE, AppearanceMode.SYSTEM.key))
    }

    fun set(context: Context, value: Boolean) {
        dynamic = value
        prefs(context).edit().putBoolean(KEY_DYNAMIC, value).apply()
    }

    fun setAppearance(context: Context, mode: AppearanceMode) {
        appearance = mode
        prefs(context).edit().putString(KEY_APPEARANCE, mode.key).apply()
    }

    private fun prefs(context: Context) =
        context.getSharedPreferences("miao", Context.MODE_PRIVATE)
}

@Composable
fun MiaoTheme(content: @Composable () -> Unit) {
    val context = LocalContext.current
    val dark = when (ThemePrefs.appearance) {
        AppearanceMode.SYSTEM -> isSystemInDarkTheme()
        AppearanceMode.LIGHT -> false
        AppearanceMode.DARK -> true
    }
    val scheme = when {
        ThemePrefs.dynamic && Build.VERSION.SDK_INT >= Build.VERSION_CODES.S ->
            if (dark) dynamicDarkColorScheme(context) else dynamicLightColorScheme(context)
        dark -> Dark
        else -> Light
    }
    MaterialTheme(colorScheme = scheme, content = content)
}

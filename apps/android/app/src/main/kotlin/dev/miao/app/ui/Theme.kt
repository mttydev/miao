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
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.unit.Density

val MiaoBlue = Color(0xFF007AFF)
val MiaoVermilion = Color(0xFFB4471F)
val MiaoGreen = Color(0xFF34C759)
val MiaoOrange = Color(0xFFFF9500)
val MiaoRed = Color(0xFFFF3B30)
val MiaoPurple = Color(0xFFAF52DE)
val MiaoIndigo = Color(0xFF5856D6)
val MiaoTeal = Color(0xFF00B4D8)

@Immutable
data class MiaoPalette(
    val isDark: Boolean,
    val canvas: Color,
    val groupedBackground: Color,
    val cardBackground: Color,
    val drawerBackground: Color,
    val composerBackground: Color,
    val chromeSurface: Color,
    val assistantBubble: Color,
    val userBubble: Color,
    val subtleFill: Color,
    val hairline: Color,
    val primaryText: Color,
    val secondaryText: Color,
    val tertiaryText: Color,
    val codeBackground: Color,
    val codeHeaderBackground: Color,
    val accent: Color,
)

private val LightPalette = MiaoPalette(
    isDark = false,
    canvas = Color(0xFFFFFFFF),
    groupedBackground = Color(0xFFF2F2F7),
    cardBackground = Color(0xFFFFFFFF),
    drawerBackground = Color(0xFFF8F8FA),
    composerBackground = Color(0xFFF5F5F7),
    chromeSurface = Color(0xFFF2F2F7),
    assistantBubble = Color(0xFFF2F2F7),
    userBubble = MiaoBlue,
    subtleFill = Color(0x0F000000),
    hairline = Color(0x14000000),
    primaryText = Color(0xFF111114),
    secondaryText = Color(0xFF6E6E73),
    tertiaryText = Color(0xFF8E8E93),
    codeBackground = Color(0xFF1C1C1E),
    codeHeaderBackground = Color(0xFF2C2C2E),
    accent = MiaoBlue,
)

private val DarkPalette = MiaoPalette(
    isDark = true,
    canvas = Color(0xFF000000),
    groupedBackground = Color(0xFF0B0B0F),
    cardBackground = Color(0xFF1C1C1E),
    drawerBackground = Color(0xFF121215),
    composerBackground = Color(0xFF1C1C1E),
    chromeSurface = Color(0xFF1C1C1E),
    assistantBubble = Color(0xFF242426),
    userBubble = MiaoBlue,
    subtleFill = Color(0x16FFFFFF),
    hairline = Color(0x1AFFFFFF),
    primaryText = Color(0xFFF5F5F7),
    secondaryText = Color(0xFF98989F),
    tertiaryText = Color(0xFF6E6E73),
    codeBackground = Color(0xFF141416),
    codeHeaderBackground = Color(0xFF232326),
    accent = MiaoBlue,
)

val LocalMiaoPalette = staticCompositionLocalOf { LightPalette }

private val LightScheme = lightColorScheme(
    primary = MiaoBlue,
    onPrimary = Color.White,
    secondary = MiaoIndigo,
    onSecondary = Color.White,
    tertiary = MiaoTeal,
    background = Color(0xFFFFFFFF),
    onBackground = Color(0xFF111114),
    surface = Color(0xFFFFFFFF),
    onSurface = Color(0xFF111114),
    surfaceVariant = Color(0xFFF2F2F7),
    onSurfaceVariant = Color(0xFF6E6E73),
    outline = Color(0x26000000),
    outlineVariant = Color(0x14000000),
    error = MiaoRed,
    onError = Color.White,
)

private val DarkScheme = darkColorScheme(
    primary = MiaoBlue,
    onPrimary = Color.White,
    secondary = Color(0xFF7D7AFF),
    onSecondary = Color.White,
    tertiary = MiaoTeal,
    background = Color(0xFF000000),
    onBackground = Color(0xFFF5F5F7),
    surface = Color(0xFF1C1C1E),
    onSurface = Color(0xFFF5F5F7),
    surfaceVariant = Color(0xFF2C2C2E),
    onSurfaceVariant = Color(0xFF98989F),
    outline = Color(0x33FFFFFF),
    outlineVariant = Color(0x1AFFFFFF),
    error = Color(0xFFFF453A),
    onError = Color.White,
)

enum class AppearanceMode(val key: String, val labelZh: String) {
    SYSTEM("system", "跟随系统"),
    LIGHT("light", "浅色"),
    DARK("dark", "深色"),
    ;

    companion object {
        fun fromKey(raw: String?): AppearanceMode = entries.firstOrNull { it.key == raw } ?: SYSTEM
    }
}

enum class LocalSessionSortOrder(val key: String, val labelZh: String) {
    LAST_INPUT("lastInput", "最后输入"),
    CREATED("created", "创建时间"),
    TITLE("title", "名称排序"),
    ;

    companion object {
        fun fromKey(raw: String?): LocalSessionSortOrder = entries.firstOrNull { it.key == raw } ?: LAST_INPUT
    }
}

object ThemePrefs {
    private const val KEY_DYNAMIC = "ui_dynamic_color"
    private const val KEY_APPEARANCE = "ui_appearance_mode"
    private const val KEY_FONT_SCALE = "ui_font_scale"
    private const val KEY_KEEP_AWAKE = "ui_keep_awake"
    private const val KEY_HAPTICS = "ui_haptics"
    private const val KEY_TASK_NOTIFICATIONS = "ui_task_notifications"
    private const val KEY_REMOTE_ENABLED = "ui_remote_enabled"
    private const val KEY_LOCAL_SORT_ORDER = "ui_local_sort_order"

    var dynamic by mutableStateOf(false)
        private set
    var appearance by mutableStateOf(AppearanceMode.SYSTEM)
        private set
    var fontScale by mutableIntStateOf(0) // -1 small, 0 default, 1 large, 2 xl
        private set
    var keepAwake by mutableStateOf(false)
        private set
    var haptics by mutableStateOf(true)
        private set
    var taskNotifications by mutableStateOf(true)
        private set
    var remoteEnabled by mutableStateOf(false)
        private set
    var localSessionSortOrder by mutableStateOf(LocalSessionSortOrder.LAST_INPUT)
        private set

    fun load(context: Context) {
        val p = prefs(context)
        dynamic = p.getBoolean(KEY_DYNAMIC, false)
        appearance = AppearanceMode.fromKey(p.getString(KEY_APPEARANCE, AppearanceMode.SYSTEM.key))
        fontScale = p.getInt(KEY_FONT_SCALE, 0).coerceIn(-1, 2)
        keepAwake = p.getBoolean(KEY_KEEP_AWAKE, false)
        haptics = p.getBoolean(KEY_HAPTICS, true)
        taskNotifications = p.getBoolean(KEY_TASK_NOTIFICATIONS, true)
        remoteEnabled = p.getBoolean(KEY_REMOTE_ENABLED, false)
        localSessionSortOrder = LocalSessionSortOrder.fromKey(
            p.getString(KEY_LOCAL_SORT_ORDER, LocalSessionSortOrder.LAST_INPUT.key),
        )
    }

    fun set(context: Context, value: Boolean) {
        dynamic = value
        prefs(context).edit().putBoolean(KEY_DYNAMIC, value).apply()
    }

    fun setAppearance(context: Context, mode: AppearanceMode) {
        appearance = mode
        prefs(context).edit().putString(KEY_APPEARANCE, mode.key).apply()
    }

    fun setFontScale(context: Context, value: Int) {
        fontScale = value.coerceIn(-1, 2)
        prefs(context).edit().putInt(KEY_FONT_SCALE, fontScale).apply()
    }

    fun setKeepAwake(context: Context, value: Boolean) {
        keepAwake = value
        prefs(context).edit().putBoolean(KEY_KEEP_AWAKE, value).apply()
    }

    fun setHaptics(context: Context, value: Boolean) {
        haptics = value
        prefs(context).edit().putBoolean(KEY_HAPTICS, value).apply()
    }

    fun setTaskNotifications(context: Context, value: Boolean) {
        taskNotifications = value
        prefs(context).edit().putBoolean(KEY_TASK_NOTIFICATIONS, value).apply()
    }

    fun setRemoteEnabled(context: Context, value: Boolean) {
        remoteEnabled = value
        prefs(context).edit().putBoolean(KEY_REMOTE_ENABLED, value).apply()
    }

    fun setLocalSessionSortOrder(context: Context, order: LocalSessionSortOrder) {
        localSessionSortOrder = order
        prefs(context).edit().putString(KEY_LOCAL_SORT_ORDER, order.key).apply()
    }

    fun fontScaleMultiplier(): Float = when (fontScale) {
        -1 -> 0.90f
        1 -> 1.10f
        2 -> 1.22f
        else -> 1.0f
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
        dark -> DarkScheme
        else -> LightScheme
    }
    val palette = if (dark) DarkPalette else LightPalette
    val currentDensity = LocalDensity.current
    val scaledDensity = Density(
        density = currentDensity.density,
        fontScale = currentDensity.fontScale * ThemePrefs.fontScaleMultiplier(),
    )
    CompositionLocalProvider(
        LocalMiaoPalette provides palette,
        LocalDensity provides scaledDensity,
    ) {
        MaterialTheme(colorScheme = scheme, content = content)
    }
}

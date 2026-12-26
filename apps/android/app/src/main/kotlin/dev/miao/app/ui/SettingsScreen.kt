package dev.miao.app.ui

import android.Manifest
import android.os.Build
import androidx.activity.ComponentActivity
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.material.icons.rounded.Archive
import androidx.compose.material.icons.rounded.DarkMode
import androidx.compose.material.icons.rounded.Delete
import androidx.compose.material.icons.rounded.Sort
import androidx.compose.material.icons.rounded.Unarchive
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.ArrowBack
import androidx.compose.material.icons.rounded.AccountBalanceWallet
import androidx.compose.material.icons.rounded.BatteryChargingFull
import androidx.compose.material.icons.rounded.Check
import androidx.compose.material.icons.rounded.ChevronRight
import androidx.compose.material.icons.rounded.ContentCopy
import androidx.compose.material.icons.rounded.DeleteSweep
import androidx.compose.material.icons.rounded.DesktopWindows
import androidx.compose.material.icons.rounded.FormatSize
import androidx.compose.material.icons.rounded.Info
import androidx.compose.material.icons.rounded.Key
import androidx.compose.material.icons.rounded.LightMode
import androidx.compose.material.icons.rounded.MenuBook
import androidx.compose.material.icons.rounded.NotificationsActive
import androidx.compose.material.icons.rounded.Palette
import androidx.compose.material.icons.rounded.Person
import androidx.compose.material.icons.rounded.QrCodeScanner
import androidx.compose.material.icons.rounded.Vibration
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.Surface
import androidx.compose.material3.Switch
import androidx.compose.material3.SwitchDefaults
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import dev.miao.app.AppModel
import dev.miao.app.BuildConfig
import dev.miao.app.HostClient
import dev.miao.app.KeepAlive
import dev.miao.app.TaskNotifier
import dev.miao.app.local.LocalAgent
import kotlinx.coroutines.delay

@Composable
fun SettingsScreen(
    model: AppModel,
    agent: LocalAgent,
    onOpenAccount: () -> Unit,
    onOpenPairing: () -> Unit,
    onOpenProviders: (HostClient) -> Unit,
    onOpenLocalProviders: () -> Unit,
    onOpenArchivedSession: (String) -> Unit,
    onOpenGuide: () -> Unit,
    onClose: () -> Unit,
) {
    val palette = LocalMiaoPalette.current
    val context = LocalContext.current
    var showClearConfirm by rememberSaveable { mutableStateOf(false) }
    var showArchivedDialog by rememberSaveable { mutableStateOf(false) }
    val notificationPermissionLauncher = rememberLauncherForActivityResult(
        contract = ActivityResultContracts.RequestPermission(),
    ) { granted ->
        ThemePrefs.setTaskNotifications(context, granted)
    }

    Surface(color = palette.groupedBackground, modifier = Modifier.fillMaxSize()) {
        Column(Modifier.fillMaxSize().statusBarsPadding().navigationBarsPadding()) {
            // Top Header
            Row(
                modifier = Modifier.fillMaxWidth().padding(horizontal = 8.dp, vertical = 8.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                IconButton(onClick = onClose) {
                    Icon(Icons.AutoMirrored.Rounded.ArrowBack, contentDescription = "返回", tint = palette.accent)
                }
                Text(
                    "设置",
                    fontSize = 18.sp,
                    fontWeight = FontWeight.SemiBold,
                    color = palette.primaryText,
                    modifier = Modifier.weight(1f),
                )
            }

            Column(
                modifier = Modifier
                    .fillMaxSize()
                    .verticalScroll(rememberScrollState())
                    .padding(horizontal = 16.dp)
                    .padding(bottom = 28.dp),
                verticalArrangement = Arrangement.spacedBy(18.dp),
            ) {
                // 1. Remote Control & Account
                SettingsSection("远程控制与电脑") {
                    SettingsNavRow(
                        icon = Icons.Rounded.Person,
                        badgeColor = MiaoBlue,
                        title = "miao 账号",
                        trailingText = if (model.accountSignedIn) "已登录 · mhub" else "未登录",
                        onClick = onOpenAccount,
                    )
                    model.walletSnapshot?.let { wallet ->
                        val window = dev.miao.core.MiaoPricingWindow.current()
                        SettingsDivider()
                        SettingsNavRow(
                            icon = Icons.Rounded.AccountBalanceWallet,
                            badgeColor = MiaoOrange,
                            title = "miao.biz 钱包",
                            trailingText = "${window.shortLabel} · ${wallet.formattedHeadlineAmount}",
                            onClick = onOpenAccount,
                        )
                    }
                    SettingsDivider()
                    SettingsNavRow(
                        icon = Icons.Rounded.QrCodeScanner,
                        badgeColor = MiaoIndigo,
                        title = "扫码配对新电脑",
                        trailingText = "${model.hosts.size} 台",
                        onClick = onOpenPairing,
                    )
                    for (record in model.hosts) {
                        val client = model.hostClient(record.id) ?: continue
                        SettingsDivider()
                        SettingsNavRow(
                            icon = Icons.Rounded.DesktopWindows,
                            badgeColor = if (client.ready) MiaoGreen else MiaoOrange,
                            title = record.host.label,
                            trailingText = if (client.ready) "在线 · 模型配置" else "连接中",
                            onClick = { onOpenProviders(client) },
                        )
                    }
                }

                // 2. Appearance
                SettingsSection("外观") {
                    ConfigDropdownRow(
                        label = "外观模式",
                        currentText = ThemePrefs.appearance.labelZh,
                        options = AppearanceMode.entries.map { it.key to it.labelZh },
                        selectedKey = ThemePrefs.appearance.key,
                        onSelect = { ThemePrefs.setAppearance(context, AppearanceMode.fromKey(it)) },
                        leadingIcon = Icons.Rounded.DarkMode,
                        badgeColor = MiaoIndigo,
                    )
                    SettingsDivider()
                    val scaleOptions = listOf("-1" to "小", "0" to "标准", "1" to "大", "2" to "特大")
                    ConfigDropdownRow(
                        label = "字体大小",
                        currentText = scaleOptions.firstOrNull { it.first == ThemePrefs.fontScale.toString() }?.second ?: "标准",
                        options = scaleOptions,
                        selectedKey = ThemePrefs.fontScale.toString(),
                        onSelect = { ThemePrefs.setFontScale(context, it.toIntOrNull() ?: 0) },
                        leadingIcon = Icons.Rounded.FormatSize,
                        badgeColor = MiaoBlue,
                    )
                    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
                        SettingsDivider()
                        SettingsToggleRow(
                            icon = Icons.Rounded.Palette,
                            badgeColor = MiaoPurple,
                            title = "跟随系统动态取色 (Material You)",
                            checked = ThemePrefs.dynamic,
                            onCheckedChange = { ThemePrefs.set(context, it) },
                        )
                    }
                }

                // 3. Interaction & Keep-Alive
                SettingsSection("交互与后台") {
                    SettingsToggleRow(
                        icon = Icons.Rounded.NotificationsActive,
                        badgeColor = MiaoOrange,
                        title = "任务完成通知（AI 回复/远程审批）",
                        checked = ThemePrefs.taskNotifications && TaskNotifier.hasSystemPermission(context),
                        onCheckedChange = { enabled ->
                            if (enabled && Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU && !TaskNotifier.hasSystemPermission(context)) {
                                notificationPermissionLauncher.launch(Manifest.permission.POST_NOTIFICATIONS)
                            } else {
                                ThemePrefs.setTaskNotifications(context, enabled)
                            }
                        },
                    )
                    SettingsDivider()
                    SettingsToggleRow(
                        icon = Icons.Rounded.LightMode,
                        badgeColor = MiaoOrange,
                        title = "保持屏幕常亮",
                        checked = ThemePrefs.keepAwake,
                        onCheckedChange = { ThemePrefs.setKeepAwake(context, it) },
                    )
                    SettingsDivider()
                    SettingsToggleRow(
                        icon = Icons.Rounded.Vibration,
                        badgeColor = MiaoTeal,
                        title = "触觉反馈",
                        checked = ThemePrefs.haptics,
                        onCheckedChange = { ThemePrefs.setHaptics(context, it) },
                    )
                    SettingsDivider()
                    SettingsNavRow(
                        icon = Icons.Rounded.BatteryChargingFull,
                        badgeColor = MiaoGreen,
                        title = "后台保活",
                        trailingText = if (KeepAlive.shouldRemind(context)) "去开启" else "已允许",
                        onClick = {
                            (context as? ComponentActivity)?.let { KeepAlive.requestExemption(it) }
                        },
                    )
                }

                // 4. Local Storage
                SettingsSection("本机数据") {
                    ConfigDropdownRow(
                        label = "会话排序方式",
                        currentText = ThemePrefs.localSessionSortOrder.labelZh,
                        options = LocalSessionSortOrder.entries.map { it.key to it.labelZh },
                        selectedKey = ThemePrefs.localSessionSortOrder.key,
                        onSelect = { ThemePrefs.setLocalSessionSortOrder(context, LocalSessionSortOrder.fromKey(it)) },
                        leadingIcon = Icons.Rounded.Sort,
                        badgeColor = MiaoTeal,
                    )
                    SettingsDivider()
                    SettingsNavRow(
                        icon = Icons.Rounded.Archive,
                        badgeColor = MiaoOrange,
                        title = "已归档会话",
                        trailingText = "${agent.archivedSessions.size} 个",
                        onClick = { showArchivedDialog = true },
                    )
                    SettingsDivider()
                    SettingsNavRow(
                        icon = Icons.Rounded.Key,
                        badgeColor = MiaoIndigo,
                        title = "本机已配置服务商",
                        trailingText = "${agent.providers.size} 个",
                        onClick = onOpenLocalProviders,
                    )
                    SettingsDivider()
                    SettingsNavRow(
                        icon = Icons.Rounded.DeleteSweep,
                        badgeColor = MiaoRed,
                        title = "清空当前本机对话",
                        trailingText = "${agent.activeSessions.size} 个会话",
                        onClick = { showClearConfirm = true },
                    )
                }

                // 5. Help & About
                SettingsSection("帮助与关于") {
                    SettingsNavRow(
                        icon = Icons.Rounded.MenuBook,
                        badgeColor = MiaoBlue,
                        title = "从零上手使用手册",
                        trailingText = "",
                        onClick = onOpenGuide,
                    )
                    SettingsDivider()
                    Row(
                        modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 13.dp),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(12.dp),
                    ) {
                        SettingsIconBadge(Icons.Rounded.Info, Color(0xFF636366))
                        Text("版本", fontSize = 15.5.sp, color = palette.primaryText, modifier = Modifier.weight(1f))
                        Text("v${BuildConfig.VERSION_NAME}", fontSize = 14.5.sp, color = palette.secondaryText)
                    }
                }
            }
        }
    }

    if (showArchivedDialog) {
        val archived = agent.archivedSessions
        AlertDialog(
            onDismissRequest = { showArchivedDialog = false },
            title = { Text("已归档会话 (${archived.size})") },
            text = {
                if (archived.isEmpty()) {
                    Text("暂无已归档会话。在侧边栏长按或点会话右侧菜单即可归档。", fontSize = 13.5.sp, color = palette.secondaryText)
                } else {
                    Column(
                        modifier = Modifier.fillMaxWidth().verticalScroll(rememberScrollState()),
                        verticalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        for (session in archived) {
                            Surface(
                                shape = RoundedCornerShape(12.dp),
                                color = palette.groupedBackground,
                                modifier = Modifier.fillMaxWidth().clickable {
                                    showArchivedDialog = false
                                    agent.unarchiveSession(session.id)
                                    onOpenArchivedSession(session.id)
                                },
                            ) {
                                Row(
                                    modifier = Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 10.dp),
                                    verticalAlignment = Alignment.CenterVertically,
                                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                                ) {
                                    Column(Modifier.weight(1f)) {
                                        Text(
                                            session.title.ifBlank { "新对话" },
                                            fontSize = 14.sp,
                                            fontWeight = FontWeight.Medium,
                                            color = palette.primaryText,
                                            maxLines = 1,
                                            overflow = TextOverflow.Ellipsis,
                                        )
                                        Text(
                                            "${session.messages.size} 条消息",
                                            fontSize = 12.sp,
                                            color = palette.secondaryText,
                                        )
                                    }
                                    IconButton(onClick = { agent.unarchiveSession(session.id) }, modifier = Modifier.size(34.dp)) {
                                        Icon(Icons.Rounded.Unarchive, contentDescription = "取消归档", tint = palette.accent, modifier = Modifier.size(18.dp))
                                    }
                                    IconButton(onClick = { agent.deleteSession(session.id) }, modifier = Modifier.size(34.dp)) {
                                        Icon(Icons.Rounded.Delete, contentDescription = "删除", tint = MiaoRed, modifier = Modifier.size(18.dp))
                                    }
                                }
                            }
                        }
                    }
                }
            },
            confirmButton = { TextButton(onClick = { showArchivedDialog = false }) { Text("关闭") } },
        )
    }

    if (showClearConfirm) {
        AlertDialog(
            onDismissRequest = { showClearConfirm = false },
            title = { Text("清空当前本机对话") },
            text = { Text("将清除当前选中的本机对话消息，其他会话与远程电脑会话不受影响。") },
            confirmButton = {
                Button(
                    colors = ButtonDefaults.buttonColors(containerColor = MiaoRed),
                    onClick = { agent.clear(); showClearConfirm = false },
                ) { Text("清空") }
            },
            dismissButton = { TextButton(onClick = { showClearConfirm = false }) { Text("取消") } },
        )
    }
}

@Composable
private fun SettingsSection(title: String, content: @Composable ColumnScope.() -> Unit) {
    val palette = LocalMiaoPalette.current
    Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
        Text(
            text = title,
            fontSize = 12.5.sp,
            fontWeight = FontWeight.SemiBold,
            color = palette.secondaryText,
            modifier = Modifier.padding(horizontal = 12.dp),
        )
        Surface(
            shape = RoundedCornerShape(18.dp),
            color = palette.cardBackground,
            border = BorderStroke(0.75.dp, palette.hairline),
            modifier = Modifier.fillMaxWidth(),
        ) {
            Column(content = content)
        }
    }
}

@Composable
private fun SettingsDivider() {
    HorizontalDivider(color = LocalMiaoPalette.current.hairline, modifier = Modifier.padding(start = 56.dp, end = 16.dp))
}

@Composable
private fun SettingsIconBadge(icon: ImageVector, color: Color) {
    Box(
        contentAlignment = Alignment.Center,
        modifier = Modifier.size(28.dp).background(color, RoundedCornerShape(7.dp)),
    ) {
        Icon(icon, contentDescription = null, tint = Color.White, modifier = Modifier.size(17.dp))
    }
}

@Composable
private fun SettingsNavRow(
    icon: ImageVector,
    badgeColor: Color,
    title: String,
    trailingText: String,
    onClick: () -> Unit,
) {
    val palette = LocalMiaoPalette.current
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .clickable(onClick = onClick)
            .padding(horizontal = 16.dp, vertical = 13.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        SettingsIconBadge(icon, badgeColor)
        Text(title, fontSize = 15.5.sp, color = palette.primaryText, modifier = Modifier.weight(1f), maxLines = 1, overflow = TextOverflow.Ellipsis)
        if (trailingText.isNotBlank()) {
            Text(trailingText, fontSize = 14.sp, color = palette.secondaryText, maxLines = 1, overflow = TextOverflow.Ellipsis)
        }
        Icon(Icons.Rounded.ChevronRight, contentDescription = null, tint = palette.tertiaryText, modifier = Modifier.size(18.dp))
    }
}

@Composable
private fun SettingsToggleRow(
    icon: ImageVector,
    badgeColor: Color,
    title: String,
    checked: Boolean,
    onCheckedChange: (Boolean) -> Unit,
) {
    val palette = LocalMiaoPalette.current
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .clickable { onCheckedChange(!checked) }
            .padding(horizontal = 16.dp, vertical = 9.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        SettingsIconBadge(icon, badgeColor)
        Text(title, fontSize = 15.5.sp, color = palette.primaryText, modifier = Modifier.weight(1f))
        Switch(
            checked = checked,
            onCheckedChange = onCheckedChange,
            colors = SwitchDefaults.colors(checkedThumbColor = Color.White, checkedTrackColor = MiaoGreen),
        )
    }
}

@Composable
fun UserGuideScreen(onClose: () -> Unit) {
    val palette = LocalMiaoPalette.current

    Surface(color = palette.groupedBackground, modifier = Modifier.fillMaxSize()) {
        Column(Modifier.fillMaxSize().statusBarsPadding().navigationBarsPadding()) {
            Row(
                modifier = Modifier.fillMaxWidth().padding(horizontal = 8.dp, vertical = 8.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                IconButton(onClick = onClose) {
                    Icon(Icons.AutoMirrored.Rounded.ArrowBack, contentDescription = "返回", tint = palette.accent)
                }
                Text("使用手册", fontSize = 18.sp, fontWeight = FontWeight.SemiBold, color = palette.primaryText)
            }

            Column(
                modifier = Modifier
                    .fillMaxSize()
                    .verticalScroll(rememberScrollState())
                    .padding(horizontal = 16.dp)
                    .padding(bottom = 28.dp),
                verticalArrangement = Arrangement.spacedBy(16.dp),
            ) {
                GuideCard("1. 在电脑端安装 mtty 与 miao") {
                    Text("推荐前往官网下载页直接安装桌面端 / 终端（国内直连免代理）：", fontSize = 13.5.sp, color = palette.secondaryText)
                    GuideCommandBox("https://miao.biz/zh/docs/getting-started/")
                    Text("macOS / Linux 终端一键安装 miao CLI：", fontSize = 13.5.sp, color = palette.secondaryText)
                    GuideCommandBox("curl -fsSL https://miao.biz/install | bash")
                    Text("Windows PowerShell 安装 miao CLI：", fontSize = 13.5.sp, color = palette.secondaryText)
                    GuideCommandBox("irm https://miao.biz/install.ps1 | iex")
                }

                GuideCard("2. 一键开启电脑端远程控制") {
                    Text("在电脑端打开 mtty 终端或桌面端，在软件内使用同一个 GitHub 账号登录并开启「远程控制」即可自动被手机发现。", fontSize = 13.5.sp, lineHeight = 20.sp, color = palette.secondaryText)
                    Text("或在终端直接启动远程控制主机：", fontSize = 13.sp, color = palette.secondaryText)
                    GuideCommandBox("miao remote")
                    Text("电脑端配合 mtty 终端使用时，手机端可直接浏览目录新建/关闭终端标签页，并实时识别 agy / codex / claude / gemini / miao 运行环境。", fontSize = 13.5.sp, lineHeight = 20.sp, color = palette.secondaryText)
                }

                GuideCard("3. 手机端连接与常用技巧") {
                    GuideTip("开启远程控制", "打开左侧栏底部「远程控制」开关，登录同一 GitHub 账号后自动发现并连接所有在线电脑，也可点击右上角扫码配对。")
                    GuideTip("切换模型与 skip-permissions", "点击顶部「当前在 agy 中 · 模型」状态条或输入框右下角模型胶囊，即可切换模型、推理强度和执行模式（含 skip-permissions 免确认模式）。")
                    GuideTip("终端权限确认弹窗", "当电脑终端弹出信任文件夹或 Bash 命令权限确认时，手机端会自动弹出确认框，点选即可遥控确认。")
                    GuideTip("查看配额用量与立即发送", "输入 /usage 或点击输入框 # 按钮可非交互式查看配额；任务运行中发送消息可选择立即发送 (Alt+M) 或加入排队。")
                    GuideTip("双击选词与代码复制", "双击任意助手气泡可直接在气泡内划词选择，代码块右上角支持一键复制。")
                }
            }
        }
    }
}

@Composable
private fun GuideCard(title: String, content: @Composable ColumnScope.() -> Unit) {
    val palette = LocalMiaoPalette.current
    Surface(
        shape = RoundedCornerShape(18.dp),
        color = palette.cardBackground,
        border = BorderStroke(0.75.dp, palette.hairline),
        modifier = Modifier.fillMaxWidth(),
    ) {
        Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
            Text(title, fontSize = 16.sp, fontWeight = FontWeight.Bold, color = palette.primaryText)
            content()
        }
    }
}

@Composable
private fun GuideCommandBox(command: String) {
    val palette = LocalMiaoPalette.current
    val context = LocalContext.current
    var copied by remember { mutableStateOf(false) }
    LaunchedEffect(copied) {
        if (copied) {
            delay(1500)
            copied = false
        }
    }
    Surface(
        shape = RoundedCornerShape(12.dp),
        color = palette.codeBackground,
        modifier = Modifier.fillMaxWidth(),
    ) {
        Row(
            modifier = Modifier.padding(horizontal = 12.dp, vertical = 10.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Text(
                text = command,
                fontFamily = FontFamily.Monospace,
                fontSize = 12.sp,
                color = Color(0xFFF2F2F7),
                modifier = Modifier.weight(1f),
            )
            Icon(
                imageVector = if (copied) Icons.Rounded.Check else Icons.Rounded.ContentCopy,
                contentDescription = "复制命令",
                tint = if (copied) MiaoGreen else Color(0xFFD1D1D6),
                modifier = Modifier.size(16.dp).clickable {
                    copyToClipboard(context, "command", command)
                    copied = true
                },
            )
        }
    }
}

@Composable
private fun GuideTip(title: String, detail: String) {
    val palette = LocalMiaoPalette.current
    Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
        Text(title, fontSize = 14.sp, fontWeight = FontWeight.SemiBold, color = palette.primaryText)
        Text(detail, fontSize = 13.sp, lineHeight = 19.sp, color = palette.secondaryText)
    }
}

package dev.miao.app.ui

import android.content.Intent
import android.net.Uri
import android.os.Build
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Surface
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import dev.miao.app.AppModel
import dev.miao.app.HostClient
import dev.miao.app.KeepAlive
import dev.miao.app.local.LocalAgent
import dev.miao.app.local.LocalPresets
import dev.miao.app.local.LocalProvider

/**
 * Dedicated full-screen Settings page with expanded controls and in-app User Guide
 * matching iOS #3589, #3590, #3591, #3593.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun SettingsScreen(
    model: AppModel,
    agent: LocalAgent,
    onOpenAccount: () -> Unit,
    onOpenPairing: () -> Unit,
    onOpenProviders: (HostClient) -> Unit,
    onClose: () -> Unit,
) {
    val context = LocalContext.current
    var showLocalConfig by remember { mutableStateOf(false) }
    var showGuide by remember { mutableStateOf(false) }
    var mcpDraft by remember(agent.mcpURL) { mutableStateOf(agent.mcpURL ?: "") }

    Scaffold(
        topBar = {
            TopAppBar(
                title = { Text("设置", fontWeight = FontWeight.SemiBold) },
                actions = {
                    BlueDoneButton("完成", onClick = onClose)
                },
            )
        },
    ) { padding ->
        Column(
            Modifier
                .fillMaxSize()
                .padding(padding)
                .verticalScroll(rememberScrollState())
                .padding(horizontal = 16.dp, vertical = 12.dp),
            verticalArrangement = Arrangement.spacedBy(16.dp),
        ) {
            // 1. Hub Account & Relay
            SettingsCard(title = "远程账户与中继") {
                Text(
                    if (model.accountSignedIn) "已登录中继账户（${model.accountURL.ifBlank { model.defaultAccountURL }}）"
                    else "登录与电脑端 mtty 相同的 GitHub 账号即可自动发现电脑，消息全程端到端加密。",
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    if (!model.accountSignedIn) {
                        BlueDoneButton("GitHub 登录") {
                            model.startOAuthSignIn(model.accountURL.ifBlank { model.defaultAccountURL }) { url ->
                                runCatching {
                                    context.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(url)))
                                }
                            }
                        }
                    }
                    OutlinedButton(onClick = onOpenAccount) {
                        Text(if (model.accountSignedIn) "账户与设备管理" else "邮箱 / 密码登录")
                    }
                    OutlinedButton(onClick = onOpenPairing) { Text("扫码配对") }
                }
                model.accountError?.let {
                    Text(it, color = MaterialTheme.colorScheme.error, style = MaterialTheme.typography.bodySmall)
                }
            }

            // 2. Connected Computers
            if (model.hosts.isNotEmpty()) {
                SettingsCard(title = "已连接电脑") {
                    for (host in model.hosts) {
                        val client = model.hostClient(host.id)
                        Row(
                            Modifier.fillMaxWidth().padding(vertical = 4.dp),
                            horizontalArrangement = Arrangement.SpaceBetween,
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Column(Modifier.weight(1f)) {
                                Text(host.host.label, fontWeight = FontWeight.Medium)
                                Text(
                                    client?.connectionDescription() ?: "未连接",
                                    style = MaterialTheme.typography.bodySmall,
                                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                                )
                            }
                            if (client != null) {
                                TextButton(onClick = { onOpenProviders(client) }) { Text("模型配置") }
                            }
                            TextButton(onClick = { model.forget(host.id) }) {
                                Text("移除", color = MaterialTheme.colorScheme.error)
                            }
                        }
                    }
                }
            }

            // 3. Local Phone-Only Assistant Config
            SettingsCard(title = "本地助手与模型") {
                Row(
                    Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Column(Modifier.weight(1f)) {
                        Text(
                            if (agent.ready) "${agent.provider.name.ifBlank { "已配置模型" }} · ${agent.provider.model}"
                            else "尚未配置本地模型 API",
                            fontWeight = FontWeight.Medium,
                        )
                        Text(
                            "无需电脑，可在手机上直接对话、联网搜索与读写本地文件。",
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }
                    OutlinedButton(onClick = { showLocalConfig = true }) { Text("配置模型") }
                }
                HorizontalDivider()
                Row(
                    Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Column(Modifier.weight(1f)) {
                        Text("默认允许本地工具", fontWeight = FontWeight.Medium)
                        Text("允许本地助手直接联网搜索、抓取网页与写入工作区", style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                    }
                    Switch(checked = agent.autoAllowTools, onCheckedChange = { agent.autoAllowTools = it })
                }
                HorizontalDivider()
                OutlinedTextField(
                    value = mcpDraft,
                    onValueChange = { mcpDraft = it },
                    label = { Text("MCP 服务器地址（可选）") },
                    placeholder = { Text("https://example.com/mcp") },
                    singleLine = true,
                    modifier = Modifier.fillMaxWidth(),
                )
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    OutlinedButton(onClick = { agent.setMcp(mcpDraft) }) { Text("保存 MCP") }
                    if (agent.mcpTools.isNotEmpty()) {
                        Text(
                            "已加载 ${agent.mcpTools.size} 个 MCP 工具",
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                            modifier = Modifier.align(Alignment.CenterVertically),
                        )
                    }
                }
                agent.mcpError?.let {
                    Text(it, color = MaterialTheme.colorScheme.error, style = MaterialTheme.typography.bodySmall)
                }
            }

            // 4. Appearance & Keep-Alive
            SettingsCard(title = "外观与后台保活") {
                Text("主题模式", style = MaterialTheme.typography.labelMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    listOf(
                        AppearanceMode.SYSTEM to "跟随系统",
                        AppearanceMode.LIGHT to "浅色",
                        AppearanceMode.DARK to "深色",
                    ).forEach { (mode, label) ->
                        val selected = ThemePrefs.appearance == mode
                        if (selected) {
                            BlueDoneButton(label) { ThemePrefs.setAppearance(context, mode) }
                        } else {
                            OutlinedButton(onClick = { ThemePrefs.setAppearance(context, mode) }) { Text(label) }
                        }
                    }
                }
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
                    Row(
                        Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.SpaceBetween,
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Column(Modifier.weight(1f)) {
                            Text("跟随壁纸动态取色（Material You）", fontWeight = FontWeight.Medium)
                        }
                        Switch(checked = ThemePrefs.dynamic, onCheckedChange = { ThemePrefs.set(context, it) })
                    }
                }
                val activity = context as? androidx.activity.ComponentActivity
                if (activity != null) {
                    HorizontalDivider()
                    Row(
                        Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.SpaceBetween,
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Column(Modifier.weight(1f)) {
                            Text("后台电池优化白名单", fontWeight = FontWeight.Medium)
                            Text("减少锁屏或切后台时远程连接与上传中断", style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                        }
                        OutlinedButton(onClick = { KeepAlive.requestExemption(activity) }) { Text("去设置") }
                    }
                }
            }

            // 5. In-App User Guide (#3589)
            SettingsCard(title = "使用指南与文档") {
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    OutlinedButton(onClick = { showGuide = true }) { Text("查看内置使用指南") }
                    OutlinedButton(onClick = {
                        runCatching {
                            context.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse("https://mtty.dev/zh/docs/getting-started/")))
                        }
                    }) { Text("mtty.dev 在线文档") }
                }
            }

            Spacer(Modifier.height(24.dp))
        }
    }

    if (showLocalConfig) {
        CardBasedLocalModelConfigDialog(agent = agent, onDismiss = { showLocalConfig = false })
    }

    if (showGuide) {
        UserGuideDialog(onDismiss = { showGuide = false })
    }
}

@Composable
private fun SettingsCard(title: String, content: @Composable () -> Unit) {
    Surface(
        shape = RoundedCornerShape(14.dp),
        tonalElevation = 1.dp,
        modifier = Modifier.fillMaxWidth(),
    ) {
        Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
            Text(title, style = MaterialTheme.typography.titleSmall, fontWeight = FontWeight.SemiBold)
            content()
        }
    }
}

/**
 * Card-based local model config dialog with preset cards and Blue Done button (iOS #3591, #3593).
 */
@Composable
fun CardBasedLocalModelConfigDialog(agent: LocalAgent, onDismiss: () -> Unit) {
    val initial = agent.provider
    var name by remember(initial.id) { mutableStateOf(initial.name) }
    var baseURL by remember(initial.id) { mutableStateOf(initial.baseURL) }
    var apiKey by remember(initial.id) { mutableStateOf(initial.apiKey) }
    var model by remember(initial.id) { mutableStateOf(initial.model) }

    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text("本地模型配置", fontWeight = FontWeight.SemiBold) },
        text = {
            Column(
                Modifier.verticalScroll(rememberScrollState()),
                verticalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                Text("快速预设", style = MaterialTheme.typography.labelMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
                for (preset in LocalPresets.all) {
                    val active = baseURL.trim().equals(preset.baseURL, ignoreCase = true)
                    Surface(
                        shape = RoundedCornerShape(10.dp),
                        color = if (active) MiaoBlue.copy(alpha = 0.1f) else MaterialTheme.colorScheme.surfaceVariant.copy(alpha = 0.45f),
                        modifier = Modifier
                            .fillMaxWidth()
                            .clickable {
                                name = preset.name
                                baseURL = preset.baseURL
                                if (model.isBlank()) model = preset.defaultModel
                            },
                    ) {
                        Column(Modifier.padding(10.dp)) {
                            Text(preset.name, fontWeight = FontWeight.Medium)
                            Text(preset.baseURL, style = MaterialTheme.typography.labelSmall, fontFamily = FontFamily.Monospace, color = MaterialTheme.colorScheme.onSurfaceVariant)
                        }
                    }
                }
                HorizontalDivider()
                OutlinedTextField(value = name, onValueChange = { name = it }, label = { Text("配置名称") }, singleLine = true, modifier = Modifier.fillMaxWidth())
                OutlinedTextField(value = baseURL, onValueChange = { baseURL = it }, label = { Text("Base URL（OpenAI 兼容）") }, singleLine = true, modifier = Modifier.fillMaxWidth())
                OutlinedTextField(value = apiKey, onValueChange = { apiKey = it }, label = { Text("API Key") }, singleLine = true, modifier = Modifier.fillMaxWidth())
                OutlinedTextField(value = model, onValueChange = { model = it }, label = { Text("模型名称") }, singleLine = true, modifier = Modifier.fillMaxWidth())
            }
        },
        confirmButton = {
            BlueDoneButton("完成") {
                val updated = LocalProvider(
                    id = initial.id,
                    name = name.trim().ifEmpty { model.trim().ifEmpty { "Custom" } },
                    baseURL = baseURL.trim(),
                    apiKey = apiKey.trim(),
                    model = model.trim(),
                )
                agent.save(updated)
                agent.select(updated.id)
                onDismiss()
            }
        },
        dismissButton = { TextButton(onClick = onDismiss) { Text("取消") } },
    )
}

@Composable
private fun UserGuideDialog(onDismiss: () -> Unit) {
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text("miao 移动端使用指南", fontWeight = FontWeight.SemiBold) },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                Text("1. 连接电脑端 mtty", fontWeight = FontWeight.SemiBold)
                Text("在电脑打开 mtty 并登录 GitHub 账号，在手机设置页使用同一个 GitHub 账号登录或直接扫码配对，即可端到端加密发现并控制所有终端标签页。", style = MaterialTheme.typography.bodySmall)
                Text("2. 远程新建与关闭终端标签页", fontWeight = FontWeight.SemiBold)
                Text("点击电脑旁的「+」浏览电脑目录（含隐藏目录与子项数）并新建 mtty 终端标签页；在会话菜单中可直接关闭电脑端的对应标签页。", style = MaterialTheme.typography.bodySmall)
                Text("3. 斜杠命令、用量查询与模型切换", fontWeight = FontWeight.SemiBold)
                Text("输入框键入「/」可呼出按字母排序的斜杠命令补全；发送 /usage 会弹出原生限额进度弹窗；在会话设置中可实时识别终端内的 agy / claude / codex / gemini / miao 并切换模型。", style = MaterialTheme.typography.bodySmall)
                Text("4. 发送图片/视频与双击选字", fontWeight = FontWeight.SemiBold)
                Text("远程输入框支持多选照片与视频（局域网自动直传、公网自动分片加密中继）；任意消息双击即可自由划词选字，也可一键复制。", style = MaterialTheme.typography.bodySmall)
            }
        },
        confirmButton = { BlueDoneButton("完成", onClick = onDismiss) },
    )
}

package dev.miao.app.ui

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import dev.miao.app.HostClient
import dev.miao.app.RemoteSession
import kotlinx.coroutines.launch

/**
 * Session settings sheet with active terminal AI CLI detection, model switching,
 * Build vs Plan agent mode descriptions, and Blue Done button (iOS #3558, #3588, #3593, #3602).
 */
@Composable
fun SessionSettingsDialog(
    remote: RemoteSession,
    client: HostClient,
    onDismiss: () -> Unit,
) {
    val scope = rememberCoroutineScope()
    var loading by remember { mutableStateOf(true) }
    var switching by remember { mutableStateOf(false) }

    LaunchedEffect(remote.summary.id) {
        loading = true
        remote.refreshSelection()
        loading = false
    }

    val sel = remote.selection
    val runtimeLabel = when (sel?.runtime?.id) {
        "agy" -> "Antigravity CLI (agy)"
        "claude" -> "Claude Code"
        "codex" -> "Codex CLI"
        "gemini" -> "Gemini CLI"
        "miao" -> "miao Agent"
        "terminal" -> "mtty 终端"
        else -> sel?.runtime?.label ?: if (remote.summary.isTerminal) "mtty 终端" else "miao"
    }

    AlertDialog(
        onDismissRequest = onDismiss,
        title = {
            Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
                Text("会话与模型设置", fontWeight = FontWeight.SemiBold)
                Text("当前运行时：$runtimeLabel", style = MaterialTheme.typography.bodySmall, color = MiaoBlue)
            }
        },
        text = {
            Column(
                Modifier.fillMaxWidth().verticalScroll(rememberScrollState()),
                verticalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                if (loading && sel == null) {
                    Row(Modifier.fillMaxWidth().padding(20.dp), horizontalArrangement = Arrangement.Center) {
                        CircularProgressIndicator()
                    }
                } else if (sel != null) {
                    if (sel.agents.isNotEmpty() && sel.runtime?.canSwitchAgent != false) {
                        Text("智能体模式", style = MaterialTheme.typography.labelMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
                        for (agent in sel.agents) {
                            val selected = sel.currentAgent == agent.name
                            val desc = agent.description.ifBlank {
                                when (agent.name.lowercase()) {
                                    "build" -> "默认执行模式：允许直接修改代码、运行命令并验证结果。"
                                    "plan" -> "只读规划模式：先调研与设计方案，不直接修改工作区文件。"
                                    else -> ""
                                }
                            }
                            Surface(
                                shape = RoundedCornerShape(10.dp),
                                color = if (selected) MiaoBlue.copy(alpha = 0.12f) else MaterialTheme.colorScheme.surfaceVariant.copy(alpha = 0.45f),
                                modifier = Modifier.fillMaxWidth().clickable(enabled = !switching) {
                                    switching = true
                                    scope.launch {
                                        remote.switchAgent(agent.name)
                                        switching = false
                                    }
                                },
                            ) {
                                Column(Modifier.padding(10.dp), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                                    Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
                                        Text(agent.name, fontWeight = FontWeight.SemiBold)
                                        if (selected) Text("当前", color = MiaoBlue, style = MaterialTheme.typography.labelSmall)
                                    }
                                    if (desc.isNotBlank()) {
                                        Text(desc, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                                    }
                                }
                            }
                        }
                        HorizontalDivider()
                    }

                    Text("切换模型", style = MaterialTheme.typography.labelMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
                    if (sel.models.isEmpty()) {
                        Text(
                            if (sel.runtime?.id == "terminal") "当前处于原生 Shell，启动 agy / claude / codex / miao 后即可在此切换模型。"
                            else "未发现可切换模型。",
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    } else {
                        for (m in sel.models) {
                            val selected = sel.currentModelID == m.modelID
                            Surface(
                                shape = RoundedCornerShape(10.dp),
                                color = if (selected) MiaoBlue.copy(alpha = 0.12f) else MaterialTheme.colorScheme.surfaceVariant.copy(alpha = 0.45f),
                                modifier = Modifier.fillMaxWidth().clickable(enabled = !switching && sel.runtime?.canSwitchModel != false) {
                                    switching = true
                                    scope.launch {
                                        remote.switchModel(m.providerID, m.modelID)
                                        switching = false
                                    }
                                },
                            ) {
                                Row(
                                    Modifier.padding(10.dp),
                                    horizontalArrangement = Arrangement.SpaceBetween,
                                    verticalAlignment = Alignment.CenterVertically,
                                ) {
                                    Column(Modifier.weight(1f)) {
                                        Text(m.name, fontWeight = FontWeight.Medium)
                                        Text(m.key, style = MaterialTheme.typography.labelSmall, fontFamily = FontFamily.Monospace, color = MaterialTheme.colorScheme.onSurfaceVariant)
                                    }
                                    if (selected) Text("当前", color = MiaoBlue, style = MaterialTheme.typography.labelSmall)
                                }
                            }
                        }
                    }
                } else {
                    Text("当前主机暂不支持远程查询模型列表（${client.record.host.label}）。", style = MaterialTheme.typography.bodySmall)
                }
            }
        },
        confirmButton = { BlueDoneButton("完成", onClick = onDismiss) },
    )
}

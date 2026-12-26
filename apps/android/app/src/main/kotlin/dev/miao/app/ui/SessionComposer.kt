package dev.miao.app.ui

import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Bundle
import android.provider.OpenableColumns
import android.speech.RecognitionListener
import android.speech.RecognizerIntent
import android.speech.SpeechRecognizer
import android.widget.Toast
import androidx.activity.compose.BackHandler
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.RepeatMode
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.Help
import androidx.compose.material.icons.automirrored.rounded.Send
import androidx.compose.material.icons.rounded.Add
import androidx.compose.material.icons.rounded.ArrowUpward
import androidx.compose.material.icons.rounded.AttachFile
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material.icons.rounded.GraphicEq
import androidx.compose.material.icons.rounded.Image
import androidx.compose.material.icons.rounded.Memory
import androidx.compose.material.icons.rounded.Mic
import androidx.compose.material.icons.rounded.PlayArrow
import androidx.compose.material.icons.rounded.Stop
import androidx.compose.material.icons.rounded.Tag
import androidx.compose.material.icons.rounded.Videocam
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import dev.miao.app.ComposerAttachment
import dev.miao.app.InteractiveQuestion
import dev.miao.app.OutboxPrompt
import dev.miao.app.OutboxStatus
import dev.miao.app.RemoteSession
import dev.miao.app.SlashSuggestion
import dev.miao.core.DictationText
import dev.miao.core.JsonValue
import dev.miao.core.OperationKind
import dev.miao.core.RemoteMethod
import dev.miao.core.RemotePermission
import java.util.Locale
import java.util.UUID
import kotlin.math.abs
import kotlinx.coroutines.launch

private val DefaultSlashCommands = listOf(
    SlashSuggestion("/resume", "恢复历史会话"),
    SlashSuggestion("/usage", "查看配额用量与重置时间", isInspection = true),
    SlashSuggestion("/plan", "规划模式 · 制定实现计划"),
    SlashSuggestion("/goal", "长任务目标模式"),
    SlashSuggestion("/teamwork", "多 Agent 协作模式"),
    SlashSuggestion("/compact", "压缩会话上下文"),
    SlashSuggestion("/model", "切换当前模型"),
    SlashSuggestion("/clear", "清空当前上下文"),
)

@Composable
internal fun OutboxCard(item: OutboxPrompt, onRetry: () -> Unit, onDismiss: () -> Unit) {
    val palette = LocalMiaoPalette.current
    val bg = if (item.status == OutboxStatus.FAILED) MiaoRed.copy(alpha = 0.12f) else palette.subtleFill
    Surface(
        shape = RoundedCornerShape(14.dp),
        color = bg,
        modifier = Modifier.fillMaxWidth(),
    ) {
        Column(Modifier.padding(12.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
            Text(
                text = item.text.ifBlank { "发送 ${item.attachments.size} 个媒体附件" },
                color = palette.primaryText,
                fontSize = 14.sp,
                maxLines = 3,
                overflow = TextOverflow.Ellipsis,
            )
            item.uploadPercent?.let { pct ->
                LinearProgressIndicator(
                    progress = { (pct / 100f).coerceIn(0f, 1f) },
                    color = palette.accent,
                    modifier = Modifier.fillMaxWidth().clip(CircleShape),
                )
            }
            item.detail?.let { Text(it, fontSize = 12.sp, color = palette.secondaryText) }
            if (item.retryable || item.status == OutboxStatus.FAILED || item.status == OutboxStatus.UNCERTAIN) {
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    if (item.retryable) OutlinedButton(onClick = onRetry) { Text("重试发送") }
                    TextButton(onClick = onDismiss) { Text("移除") }
                }
            }
        }
    }
}

@Composable
internal fun VoiceWaveformStrip(
    onFinish: () -> Unit,
    onCancel: () -> Unit,
) {
    val palette = LocalMiaoPalette.current
    val transition = rememberInfiniteTransition(label = "voiceWave")
    val phase by transition.animateFloat(
        initialValue = 0f,
        targetValue = 6f,
        animationSpec = infiniteRepeatable(tween(900, easing = LinearEasing), RepeatMode.Restart),
        label = "wavePhase",
    )

    Surface(
        shape = RoundedCornerShape(16.dp),
        color = palette.accent.copy(alpha = 0.10f),
        border = BorderStroke(0.75.dp, palette.accent.copy(alpha = 0.25f)),
        modifier = Modifier.fillMaxWidth(),
    ) {
        Row(
            modifier = Modifier.padding(horizontal = 12.dp, vertical = 8.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            Icon(Icons.Rounded.Mic, contentDescription = null, tint = palette.accent, modifier = Modifier.size(18.dp))
            Row(
                horizontalArrangement = Arrangement.spacedBy(3.dp),
                verticalAlignment = Alignment.CenterVertically,
                modifier = Modifier.weight(1f),
            ) {
                for (bar in 0 until 12) {
                    val v = abs(((phase + bar * 0.6f) % 2f) - 1f)
                    val h = (6f + v * 14f).dp
                    Box(
                        Modifier
                            .width(3.dp)
                            .height(h)
                            .background(palette.accent, CircleShape),
                    )
                }
                Spacer(Modifier.width(8.dp))
                Text("正在听写…", fontSize = 12.5.sp, color = palette.accent, fontWeight = FontWeight.Medium)
            }
            Text(
                "取消",
                fontSize = 13.sp,
                color = palette.secondaryText,
                modifier = Modifier.clip(RoundedCornerShape(8.dp)).clickable(onClick = onCancel).padding(horizontal = 6.dp, vertical = 4.dp),
            )
            Surface(
                shape = CircleShape,
                color = palette.accent,
                modifier = Modifier.clip(CircleShape).clickable(onClick = onFinish),
            ) {
                Text(
                    "完成",
                    fontSize = 12.5.sp,
                    color = Color.White,
                    fontWeight = FontWeight.SemiBold,
                    modifier = Modifier.padding(horizontal = 10.dp, vertical = 4.dp),
                )
            }
        }
    }
}

@Composable
internal fun RemoteComposer(
    remote: RemoteSession,
    attachments: List<ComposerAttachment>,
    speechActive: Boolean,
    pendingQuestion: InteractiveQuestion? = null,
    onOpenQuestion: (InteractiveQuestion) -> Unit = {},
    onPickMedia: () -> Unit,
    onPickFile: () -> Unit,
    onRemoveAttachment: (UUID) -> Unit,
    onOpenConfig: () -> Unit,
    onSpeech: () -> Unit,
    onCancelSpeech: () -> Unit,
    onSend: (queue: Boolean, immediate: Boolean) -> Unit,
) {
    val palette = LocalMiaoPalette.current
    val scope = rememberCoroutineScope()
    val execution = remote.pending["execution"]?.takeIf { it["type"]?.string == "running" }
    val running = execution != null
    val hasInput = remote.draft.trim().isNotEmpty() || attachments.isNotEmpty()
    val selection = remote.selection

    var showAttachMenu by remember { mutableStateOf(false) }
    var showSlashBar by remember(remote.summary.id) { mutableStateOf(false) }
    var showSendMenu by remember(remote.summary.id) { mutableStateOf(false) }
    BackHandler(enabled = showSlashBar) { showSlashBar = false }

    val allSlashCommands = remember(remote.clientAccess().capabilities.commands) {
        val hostCommands = remote.clientAccess().capabilities.commands.map { cmd ->
            val normalized = if (cmd.name.startsWith("/")) cmd.name else "/${cmd.name}"
            SlashSuggestion(
                command = normalized,
                description = cmd.description.ifBlank { "执行 $normalized" },
                isInspection = normalized.equals("/usage", ignoreCase = true) || normalized.equals("/quota", ignoreCase = true),
            )
        }
        val merged = LinkedHashMap<String, SlashSuggestion>()
        for (item in DefaultSlashCommands) merged[item.command.lowercase(Locale.ROOT)] = item
        for (item in hostCommands) merged.putIfAbsent(item.command.lowercase(Locale.ROOT), item)
        merged.values.toList()
    }

    val activeSlashFilter = remember(remote.draft, showSlashBar, allSlashCommands) {
        val trimmed = remote.draft.trim()
        when {
            trimmed.startsWith("/") && !trimmed.contains(" ") -> {
                allSlashCommands.filter { it.command.startsWith(trimmed, ignoreCase = true) }
            }
            showSlashBar -> allSlashCommands
            else -> emptyList()
        }
    }

    Column(
        modifier = Modifier
            .fillMaxWidth()
            .background(palette.canvas)
            .navigationBarsPadding()
            .imePadding()
            .padding(horizontal = 12.dp, vertical = 6.dp),
        verticalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        if (remote.queuedPrompts.isNotEmpty()) {
            Surface(
                shape = RoundedCornerShape(14.dp),
                color = palette.subtleFill,
                modifier = Modifier.fillMaxWidth(),
            ) {
                Row(
                    modifier = Modifier.padding(horizontal = 12.dp, vertical = 7.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.SpaceBetween,
                ) {
                    Text(
                        "已排队 ${remote.queuedPrompts.size} 条指令 · ${remote.queuedPrompts.first().text}",
                        fontSize = 12.sp,
                        color = palette.secondaryText,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                        modifier = Modifier.weight(1f),
                    )
                    Text(
                        "清空",
                        fontSize = 12.sp,
                        color = palette.accent,
                        fontWeight = FontWeight.Medium,
                        modifier = Modifier.clickable { remote.clearQueued() }.padding(start = 8.dp),
                    )
                }
            }
        }

        if (pendingQuestion != null) {
            RemotePendingQuestionBar(
                question = pendingQuestion,
                onClick = { onOpenQuestion(pendingQuestion) },
            )
        }

        val client = remote.clientAccess()
        if (running && !speechActive && RemotePermission.Prompt in client.record.grant.permissions) {
            val immediateDisabled = !client.ready || client.sending(remote.summary.id)
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(horizontal = 4.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                    CircularProgressIndicator(
                        strokeWidth = 1.8.dp,
                        color = palette.secondaryText,
                        modifier = Modifier.size(13.dp),
                    )
                    Text(
                        text = "电脑正在执行",
                        fontSize = 12.sp,
                        color = palette.secondaryText,
                    )
                }
                Spacer(Modifier.weight(1f))
                Surface(
                    shape = CircleShape,
                    color = if (immediateDisabled) palette.secondaryText.copy(alpha = 0.35f) else palette.accent,
                    modifier = Modifier
                        .clip(CircleShape)
                        .clickable(enabled = !immediateDisabled) {
                            val trimmed = remote.draft.trim()
                            if (attachments.isEmpty() && (trimmed.equals("/usage", ignoreCase = true) || trimmed.equals("/quota", ignoreCase = true))) {
                                remote.edit("")
                                remote.runInspection(trimmed, "用量与配额")
                            } else if (hasInput) {
                                onSend(false, true)
                            } else {
                                scope.launch { remote.triggerImmediateSend() }
                            }
                        },
                ) {
                    Row(
                        modifier = Modifier.padding(horizontal = 12.dp, vertical = 6.dp),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(5.dp),
                    ) {
                        Icon(
                            imageVector = Icons.AutoMirrored.Rounded.Send,
                            contentDescription = "立即发送",
                            tint = Color.White,
                            modifier = Modifier.size(13.dp),
                        )
                        Text(
                            text = "立即发送",
                            fontSize = 12.sp,
                            fontWeight = FontWeight.SemiBold,
                            color = Color.White,
                        )
                    }
                }
            }
        }

        AnimatedVisibility(visible = activeSlashFilter.isNotEmpty()) {
            Surface(
                shape = RoundedCornerShape(16.dp),
                color = palette.cardBackground,
                border = BorderStroke(0.75.dp, palette.hairline),
                shadowElevation = 2.dp,
                modifier = Modifier.fillMaxWidth(),
            ) {
                Column(Modifier.padding(vertical = 4.dp)) {
                    activeSlashFilter.take(5).forEachIndexed { idx, item ->
                        if (idx > 0) HorizontalDivider(color = palette.hairline, modifier = Modifier.padding(horizontal = 12.dp))
                        Row(
                            modifier = Modifier
                                .fillMaxWidth()
                                .clickable {
                                    showSlashBar = false
                                    if (item.isInspection) {
                                        remote.edit("")
                                        remote.runInspection(item.command, "用量与配额")
                                    } else {
                                        remote.edit("${item.command} ")
                                    }
                                }
                                .padding(horizontal = 14.dp, vertical = 9.dp),
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(10.dp),
                        ) {
                            Text(item.command, fontSize = 13.5.sp, fontWeight = FontWeight.SemiBold, color = palette.accent)
                            Text(
                                item.description,
                                fontSize = 12.5.sp,
                                color = palette.secondaryText,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                                modifier = Modifier.weight(1f),
                            )
                        }
                    }
                }
            }
        }

        if (speechActive) {
            VoiceWaveformStrip(onFinish = onSpeech, onCancel = onCancelSpeech)
        }

        Surface(
            shape = RoundedCornerShape(24.dp),
            color = palette.composerBackground,
            border = BorderStroke(0.75.dp, palette.hairline),
            modifier = Modifier.fillMaxWidth(),
        ) {
            Column(
                modifier = Modifier.padding(horizontal = 14.dp, vertical = 10.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                if (attachments.isNotEmpty()) {
                    LazyRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        items(attachments, key = { it.id }) { att ->
                            Surface(
                                shape = RoundedCornerShape(12.dp),
                                color = palette.cardBackground,
                                border = BorderStroke(0.75.dp, palette.hairline),
                            ) {
                                Row(
                                    modifier = Modifier.padding(horizontal = 10.dp, vertical = 6.dp),
                                    verticalAlignment = Alignment.CenterVertically,
                                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                                ) {
                                    Icon(
                                        imageVector = if (att.isVideo) Icons.Rounded.Videocam else Icons.Rounded.Image,
                                        contentDescription = null,
                                        tint = palette.accent,
                                        modifier = Modifier.size(16.dp),
                                    )
                                    Text(
                                        att.name,
                                        fontSize = 12.sp,
                                        color = palette.primaryText,
                                        maxLines = 1,
                                        overflow = TextOverflow.Ellipsis,
                                        modifier = Modifier.widthIn(max = 140.dp),
                                    )
                                    Icon(
                                        Icons.Rounded.Close,
                                        contentDescription = "移除附件",
                                        tint = palette.secondaryText,
                                        modifier = Modifier.size(15.dp).clickable { onRemoveAttachment(att.id) },
                                    )
                                }
                            }
                        }
                    }
                }

                Box(modifier = Modifier.fillMaxWidth().padding(top = 2.dp)) {
                    if (remote.draft.isEmpty()) {
                        Text(
                            text = selection?.composerPlaceholder ?: if (remote.summary.isTerminal) "当前在 mtty 终端内，输入命令…" else "输入消息…",
                            color = palette.tertiaryText,
                            fontSize = 15.5.sp,
                        )
                    }
                    BasicTextField(
                        value = remote.draft,
                        onValueChange = { remote.edit(it) },
                        textStyle = TextStyle(
                            color = palette.primaryText,
                            fontSize = 15.5.sp,
                            lineHeight = 22.sp,
                        ),
                        cursorBrush = SolidColor(palette.accent),
                        maxLines = 5,
                        modifier = Modifier.fillMaxWidth(),
                    )
                }

                Row(
                    modifier = Modifier.fillMaxWidth(),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                    Box {
                        Box(
                            contentAlignment = Alignment.Center,
                            modifier = Modifier
                                .size(32.dp)
                                .clip(CircleShape)
                                .clickable { showAttachMenu = true },
                        ) {
                            Icon(Icons.Rounded.Add, contentDescription = "添加附件", tint = palette.accent, modifier = Modifier.size(22.dp))
                        }
                        DropdownMenu(expanded = showAttachMenu, onDismissRequest = { showAttachMenu = false }) {
                            DropdownMenuItem(
                                text = { Text("相册图片 / 视频") },
                                leadingIcon = { Icon(Icons.Rounded.Image, contentDescription = null) },
                                onClick = { showAttachMenu = false; onPickMedia() },
                            )
                            DropdownMenuItem(
                                text = { Text("选择文件") },
                                leadingIcon = { Icon(Icons.Rounded.AttachFile, contentDescription = null) },
                                onClick = { showAttachMenu = false; onPickFile() },
                            )
                        }
                    }

                    Box(
                        contentAlignment = Alignment.Center,
                        modifier = Modifier
                            .size(32.dp)
                            .clip(CircleShape)
                            .background(if (showSlashBar) palette.accent.copy(alpha = 0.14f) else Color.Transparent, CircleShape)
                            .clickable { showSlashBar = !showSlashBar },
                    ) {
                        Icon(
                            Icons.Rounded.Tag,
                            contentDescription = "快捷指令",
                            tint = if (showSlashBar) palette.accent else palette.secondaryText,
                            modifier = Modifier.size(18.dp),
                        )
                    }

                    Spacer(Modifier.weight(1f))

                    Surface(
                        shape = CircleShape,
                        color = palette.subtleFill,
                        modifier = Modifier
                            .widthIn(max = 168.dp)
                            .clip(CircleShape)
                            .clickable(onClick = onOpenConfig),
                    ) {
                        Row(
                            modifier = Modifier.padding(horizontal = 9.dp, vertical = 5.dp),
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(4.dp),
                        ) {
                            Icon(Icons.Rounded.Memory, contentDescription = null, tint = palette.secondaryText, modifier = Modifier.size(13.dp))
                            Text(
                                text = selection?.modelPillLabel ?: "配置模型",
                                fontSize = 12.sp,
                                fontWeight = FontWeight.Medium,
                                color = palette.primaryText.copy(alpha = 0.82f),
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                        }
                    }

                    Box(
                        contentAlignment = Alignment.Center,
                        modifier = Modifier
                            .size(32.dp)
                            .clip(CircleShape)
                            .clickable(onClick = onSpeech),
                    ) {
                        Icon(
                            Icons.Rounded.Mic,
                            contentDescription = "语音输入",
                            tint = if (speechActive) palette.accent else palette.secondaryText,
                            modifier = Modifier.size(20.dp),
                        )
                    }

                    Box {
                        when {
                            hasInput -> {
                                Surface(
                                    shape = CircleShape,
                                    color = palette.accent,
                                    modifier = Modifier
                                        .size(34.dp)
                                        .clip(CircleShape)
                                        .clickable {
                                            val trimmed = remote.draft.trim()
                                            if (trimmed.equals("/usage", ignoreCase = true) || trimmed.equals("/quota", ignoreCase = true)) {
                                                remote.edit("")
                                                remote.runInspection(trimmed, "用量与配额")
                                            } else if (running) {
                                                showSendMenu = true
                                            } else {
                                                onSend(false, false)
                                            }
                                        },
                                ) {
                                    Box(contentAlignment = Alignment.Center) {
                                        Icon(Icons.Rounded.ArrowUpward, contentDescription = "发送", tint = Color.White, modifier = Modifier.size(19.dp))
                                    }
                                }
                                DropdownMenu(expanded = showSendMenu, onDismissRequest = { showSendMenu = false }) {
                                    DropdownMenuItem(
                                        text = { Text("立即发送 (Alt+M)") },
                                        leadingIcon = { Icon(Icons.Rounded.PlayArrow, contentDescription = null) },
                                        onClick = { showSendMenu = false; onSend(false, true) },
                                    )
                                    DropdownMenuItem(
                                        text = { Text("加入排队队列") },
                                        leadingIcon = { Icon(Icons.Rounded.ArrowUpward, contentDescription = null) },
                                        onClick = { showSendMenu = false; onSend(true, false) },
                                    )
                                }
                            }
                            running -> {
                                Surface(
                                    shape = CircleShape,
                                    color = palette.accent,
                                    modifier = Modifier
                                        .size(34.dp)
                                        .clip(CircleShape)
                                        .clickable {
                                            val execID = execution?.get("executionID")?.string ?: remote.summary.id
                                            scope.launch {
                                                remote.command(
                                                    RemoteMethod.SessionInterrupt,
                                                    OperationKind.Interrupt,
                                                    JsonValue.obj("executionID" to JsonValue.of(execID)),
                                                )
                                            }
                                        },
                                ) {
                                    Box(contentAlignment = Alignment.Center) {
                                        Icon(Icons.Rounded.Stop, contentDescription = "停止执行", tint = Color.White, modifier = Modifier.size(16.dp))
                                    }
                                }
                            }
                            else -> {
                                Surface(
                                    shape = CircleShape,
                                    color = palette.accent,
                                    modifier = Modifier
                                        .size(34.dp)
                                        .clip(CircleShape)
                                        .clickable(onClick = onSpeech),
                                ) {
                                    Box(contentAlignment = Alignment.Center) {
                                        Icon(Icons.Rounded.GraphicEq, contentDescription = "语音对话", tint = Color.White, modifier = Modifier.size(18.dp))
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun RemotePendingQuestionBar(
    question: InteractiveQuestion,
    onClick: () -> Unit,
) {
    val palette = LocalMiaoPalette.current
    val shape = RoundedCornerShape(16.dp)
    Surface(
        shape = shape,
        color = palette.cardBackground,
        border = BorderStroke(1.dp, MiaoBlue.copy(alpha = 0.28f)),
        shadowElevation = 3.dp,
        modifier = Modifier
            .fillMaxWidth()
            .clip(shape)
            .clickable(onClick = onClick),
    ) {
        Row(
            modifier = Modifier.padding(horizontal = 14.dp, vertical = 10.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Icon(
                imageVector = Icons.AutoMirrored.Rounded.Help,
                contentDescription = null,
                tint = MiaoBlue,
                modifier = Modifier.size(18.dp),
            )
            Text(
                text = question.items.firstOrNull()?.question?.takeIf { it.isNotBlank() } ?: "电脑有待回答的提问",
                fontSize = 13.sp,
                fontWeight = FontWeight.Medium,
                color = palette.primaryText,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier.weight(1f),
            )
            Surface(
                shape = CircleShape,
                color = MiaoBlue,
            ) {
                Text(
                    text = "弹出回答",
                    fontSize = 12.sp,
                    fontWeight = FontWeight.SemiBold,
                    color = Color.White,
                    modifier = Modifier.padding(horizontal = 10.dp, vertical = 5.dp),
                )
            }
        }
    }
}

@Composable
internal fun PendingCard(remote: RemoteSession) {
    val palette = LocalMiaoPalette.current
    val scope = rememberCoroutineScope()
    val permissions = remote.pendingPermissions()
    if (permissions.isEmpty()) return

    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
        for (item in permissions) {
            val id = item["id"]?.string ?: item["request_id"]?.string ?: item["permissionID"]?.string ?: continue
            val desc = item["action"]?.string ?: item["tool"]?.string ?: item["permission"]?.string ?: item["title"]?.string ?: "等待权限确认"
            val resources = (item["resources"]?.array ?: emptyList())
                .mapNotNull { it.string }
                .ifEmpty { listOfNotNull(item["resource"]?.string?.takeIf { it.isNotBlank() }) }
                .joinToString("\n")
            Surface(
                shape = RoundedCornerShape(16.dp),
                color = MiaoOrange.copy(alpha = 0.12f),
                border = BorderStroke(0.75.dp, MiaoOrange.copy(alpha = 0.30f)),
                modifier = Modifier.fillMaxWidth(),
            ) {
                Column(Modifier.padding(12.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    Text(desc, fontWeight = FontWeight.SemiBold, fontSize = 14.sp, color = palette.primaryText)
                    if (resources.isNotBlank()) {
                        Text(resources, fontSize = 12.sp, color = palette.secondaryText, maxLines = 4, overflow = TextOverflow.Ellipsis)
                    }
                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        BlueDoneButton("允许一次", modifier = Modifier.weight(1f)) {
                            scope.launch { remote.replyPermission(id, "once") }
                        }
                        OutlinedButton(onClick = { scope.launch { remote.replyPermission(id, "always") } }) { Text("始终允许") }
                        TextButton(onClick = { scope.launch { remote.replyPermission(id, "reject") } }) { Text("拒绝", color = MiaoRed) }
                    }
                }
            }
        }
        // Pending questions are surfaced via the single opaque bar above the composer
        // (`RemotePendingQuestionBar`) + modal dialog, avoiding duplicate overlapping cards.
    }
}

@Composable
internal fun SpeechCapture(remote: RemoteSession, onDone: () -> Unit) {
    val context = LocalContext.current
    val base = remember { remote.draft }
    var expected by remember { mutableStateOf(base) }
    DisposableEffect(Unit) {
        if (!SpeechRecognizer.isRecognitionAvailable(context)) {
            Toast.makeText(context, "当前设备暂不支持系统语音识别，可使用输入法语音输入", Toast.LENGTH_SHORT).show()
            onDone()
            return@DisposableEffect onDispose {}
        }
        val recognizer = runCatching { SpeechRecognizer.createSpeechRecognizer(context) }.getOrNull()
        if (recognizer == null) {
            Toast.makeText(context, "无法启动系统语音识别，请改用输入法语音输入", Toast.LENGTH_SHORT).show()
            onDone()
            return@DisposableEffect onDispose {}
        }
        recognizer.setRecognitionListener(object : RecognitionListener {
            override fun onReadyForSpeech(params: Bundle?) = Unit
            override fun onBeginningOfSpeech() = Unit
            override fun onRmsChanged(rmsdB: Float) = Unit
            override fun onBufferReceived(buffer: ByteArray?) = Unit
            override fun onEndOfSpeech() = Unit
            override fun onEvent(eventType: Int, params: Bundle?) = Unit
            override fun onError(error: Int) = onDone()
            override fun onPartialResults(partialResults: Bundle?) = apply(partialResults)
            override fun onResults(results: Bundle?) { apply(results); onDone() }
            private fun apply(bundle: Bundle?) {
                val spoken = bundle?.getStringArrayList(SpeechRecognizer.RESULTS_RECOGNITION)?.firstOrNull() ?: return
                if (remote.draft != expected) return
                val next = DictationText.merge(base, spoken)
                expected = next
                remote.edit(next)
            }
        })
        val intent = Intent(RecognizerIntent.ACTION_RECOGNIZE_SPEECH).apply {
            putExtra(RecognizerIntent.EXTRA_LANGUAGE_MODEL, RecognizerIntent.LANGUAGE_MODEL_FREE_FORM)
            putExtra(RecognizerIntent.EXTRA_PARTIAL_RESULTS, true)
            putExtra(RecognizerIntent.EXTRA_LANGUAGE, Locale.getDefault().toLanguageTag())
        }
        val started = runCatching { recognizer.startListening(intent) }.isSuccess
        if (!started) {
            runCatching { recognizer.destroy() }
            Toast.makeText(context, "当前系统限制绑定语音服务，请使用输入法语音输入", Toast.LENGTH_SHORT).show()
            onDone()
            return@DisposableEffect onDispose {}
        }
        onDispose {
            runCatching { recognizer.cancel() }
            runCatching { recognizer.destroy() }
        }
    }
}

private const val MAX_REMOTE_ATTACHMENT_BYTES = 50L * 1024L * 1024L

internal fun readUriAttachment(context: Context, uri: Uri): ComposerAttachment? = runCatching {
    val resolver = context.contentResolver
    val mime = resolver.getType(uri) ?: "application/octet-stream"
    val name = runCatching {
        resolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use { c ->
            if (c.moveToFirst()) c.getString(0) else null
        }
    }.getOrNull()?.takeIf { it.isNotBlank() } ?: "attachment_${System.currentTimeMillis()}"
    val out = java.io.ByteArrayOutputStream()
    val ok = resolver.openInputStream(uri)?.use { input ->
        val buf = ByteArray(16 * 1024)
        var total = 0L
        while (true) {
            val read = input.read(buf)
            if (read <= 0) break
            total += read
            if (total > MAX_REMOTE_ATTACHMENT_BYTES) return@use false
            out.write(buf, 0, read)
        }
        true
    } ?: false
    if (!ok) return@runCatching null
    ComposerAttachment(
        name = name,
        mimeType = mime,
        bytes = out.toByteArray(),
        isVideo = mime.startsWith("video/"),
    )
}.getOrNull()

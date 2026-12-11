package dev.miao.app.ui

import android.Manifest
import android.content.Intent
import android.content.pm.PackageManager
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.PickVisualMediaRequest
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.AssistChip
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import dev.miao.app.ComposerAttachment
import dev.miao.app.InteractiveQuestion
import dev.miao.app.R
import dev.miao.app.RemoteSession
import dev.miao.app.SlashSuggestion
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun SessionScreen(
    remote: RemoteSession,
    onBack: () -> Unit,
    onClosed: (() -> Unit)? = null,
) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val listState = rememberLazyListState()
    var menu by remember { mutableStateOf(false) }
    var showRename by remember { mutableStateOf(false) }
    var showSettings by remember { mutableStateOf(false) }
    var showDiff by remember { mutableStateOf(false) }
    var showCloseConfirm by remember { mutableStateOf(false) }
    var speech by remember { mutableStateOf(false) }
    var attachments by remember { mutableStateOf<List<ComposerAttachment>>(emptyList()) }
    var activeQuestion by remember { mutableStateOf<InteractiveQuestion?>(null) }

    val audioPermission = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { granted ->
        if (granted) speech = true
    }

    val mediaPicker = rememberLauncherForActivityResult(
        ActivityResultContracts.PickMultipleVisualMedia(maxItems = 5),
    ) { uris ->
        if (uris.isEmpty()) return@rememberLauncherForActivityResult
        scope.launch {
            val loaded = withContext(Dispatchers.IO) { uris.mapNotNull { readAttachment(context, it) } }
            attachments = attachments + loaded
        }
    }

    DisposableEffect(remote) {
        remote.appear()
        onDispose { remote.disappear() }
    }

    val messages = remote.visibleMessages
    LaunchedEffect(messages.size, remote.outbox.size) {
        val total = messages.size + remote.outbox.size
        if (total > 0) listState.animateScrollToItem((total - 1).coerceAtLeast(0))
    }

    val slashSuggestions = remember(remote.draft, remote.clientAccess().capabilities.commands) {
        val trimmed = remote.draft.trimStart()
        if (!trimmed.startsWith("/") || trimmed.contains(" ") || trimmed.contains("\n")) {
            emptyList()
        } else {
            val needle = trimmed.lowercase()
            val builtIns = listOf(
                SlashSuggestion("/agent", "切换智能体模式（build / plan）"),
                SlashSuggestion("/diff", "查看当前工作区变更"),
                SlashSuggestion("/model", "切换当前终端或会话模型"),
                SlashSuggestion("/usage", "查看智能体剩余用量限额", isInspection = true),
            )
            val advertised = remote.clientAccess().capabilities.commands.map { cmd ->
                val normalized = if (cmd.name.startsWith("/")) cmd.name else "/${cmd.name}"
                SlashSuggestion(normalized, cmd.description, isInspection = normalized == "/usage")
            }
            (builtIns + advertised)
                .distinctBy { it.command.lowercase() }
                .sortedBy { it.command.lowercase() }
                .filter { it.command.lowercase().startsWith(needle) }
        }
    }

    val runtimeHint = remember(remote.selection, remote.summary.isTerminal) {
        when (remote.selection?.runtime?.id) {
            "agy" -> "Antigravity CLI (agy) 运行中"
            "claude" -> "Claude Code 运行中"
            "codex" -> "Codex CLI 运行中"
            "gemini" -> "Gemini CLI 运行中"
            "terminal" -> "当前在 mtty 终端内，输入命令或 agy / codex / miao 启动 AI"
            else -> if (remote.summary.isTerminal) "当前在 mtty 终端内" else null
        }
    }

    Scaffold(
        topBar = {
            TopAppBar(
                navigationIcon = { TextButton(onClick = onBack) { Text("‹ 菜单") } },
                title = {
                    Column {
                        Text(
                            remote.timeline.title.ifBlank { remote.summary.title },
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                            fontWeight = FontWeight.SemiBold,
                        )
                        runtimeHint?.let {
                            Text(it, style = MaterialTheme.typography.labelSmall, color = MiaoBlue, maxLines = 1, overflow = TextOverflow.Ellipsis)
                        }
                    }
                },
                actions = {
                    TextButton(onClick = { remote.runInspection("/usage") }) { Text("用量") }
                    TextButton(onClick = { showSettings = true }) { Text("模型") }
                    TextButton(onClick = { menu = true }) { Text("更多") }
                    DropdownMenu(expanded = menu, onDismissRequest = { menu = false }) {
                        DropdownMenuItem(text = { Text("查看代码变更 (/diff)") }, onClick = { menu = false; showDiff = true })
                        DropdownMenuItem(text = { Text("重命名会话") }, onClick = { menu = false; showRename = true })
                        DropdownMenuItem(
                            text = { Text(if (remote.summary.pinned) "取消置顶" else "置顶会话") },
                            onClick = { menu = false; scope.launch { remote.pin(!remote.summary.pinned) } },
                        )
                        DropdownMenuItem(
                            text = { Text(if (remote.summary.archived) "取消归档" else "归档会话") },
                            onClick = { menu = false; scope.launch { remote.archive(!remote.summary.archived) } },
                        )
                        DropdownMenuItem(
                            text = { Text("导出 Markdown") },
                            onClick = {
                                menu = false
                                val send = Intent(Intent.ACTION_SEND).apply {
                                    type = "text/plain"
                                    putExtra(Intent.EXTRA_TEXT, transcriptMarkdown(context, remote.visibleMessages))
                                }
                                context.startActivity(Intent.createChooser(send, context.getString(R.string.session_export)))
                            },
                        )
                        DropdownMenuItem(
                            text = {
                                Text(
                                    if (remote.summary.isTerminal) "关闭电脑端终端标签页" else "删除会话",
                                    color = MaterialTheme.colorScheme.error,
                                )
                            },
                            onClick = { menu = false; showCloseConfirm = true },
                        )
                    }
                },
            )
        },
        bottomBar = {
            Column {
                QueuedList(remote.queuedPrompts)
                if (slashSuggestions.isNotEmpty()) {
                    LazyRow(
                        contentPadding = PaddingValues(horizontal = 10.dp, vertical = 6.dp),
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        items(slashSuggestions, key = { it.command }) { item ->
                            AssistChip(
                                onClick = {
                                    when {
                                        item.isInspection -> { remote.edit(""); remote.runInspection(item.command) }
                                        item.command == "/model" || item.command == "/agent" -> { remote.edit(""); showSettings = true }
                                        item.command == "/diff" -> { remote.edit(""); showDiff = true }
                                        else -> remote.edit("${item.command} ")
                                    }
                                },
                                label = { Text("${item.command} · ${item.description}", maxLines = 1) },
                            )
                        }
                    }
                }
                RemoteComposer(
                    remote = remote,
                    attachments = attachments,
                    speechActive = speech,
                    onPickMedia = {
                        mediaPicker.launch(PickVisualMediaRequest(ActivityResultContracts.PickVisualMedia.ImageAndVideo))
                    },
                    onRemoveAttachment = { id -> attachments = attachments.filterNot { it.id == id } },
                    onSpeech = {
                        if (speech) { speech = false; return@RemoteComposer }
                        val granted = context.checkSelfPermission(Manifest.permission.RECORD_AUDIO) == PackageManager.PERMISSION_GRANTED
                        if (granted) speech = true else audioPermission.launch(Manifest.permission.RECORD_AUDIO)
                    },
                    onSend = { queue, immediate ->
                        val trimmed = remote.draft.trim()
                        if (trimmed == "/usage" && attachments.isEmpty()) {
                            remote.edit("")
                            remote.runInspection("/usage")
                            return@RemoteComposer
                        }
                        val toSend = attachments
                        attachments = emptyList()
                        scope.launch { remote.send(queue = queue, immediate = immediate, attachments = toSend) }
                    },
                )
            }
        },
    ) { padding ->
        LazyColumn(
            state = listState,
            modifier = Modifier.fillMaxSize().padding(padding).padding(horizontal = 12.dp),
            verticalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            remote.error?.let { err ->
                item("remote-error") {
                    Surface(shape = RoundedCornerShape(10.dp), color = MaterialTheme.colorScheme.errorContainer) {
                        Text(err, color = MaterialTheme.colorScheme.onErrorContainer, modifier = Modifier.padding(10.dp), style = MaterialTheme.typography.bodySmall)
                    }
                }
            }
            items(messages) { message -> MessageCard(message) }
            items(remote.outbox, key = { it.id }) { item ->
                OutboxCard(
                    item = item,
                    onRetry = { scope.launch { remote.retry(item) } },
                    onDismiss = { remote.dismissOutbox(item.id) },
                )
            }
            item("pending") { PendingCard(remote = remote, onOpenQuestion = { activeQuestion = it }) }
            item("spacer") { Spacer(Modifier.height(12.dp)) }
        }
    }

    if (speech) SpeechCapture(remote, onDone = { speech = false })

    activeQuestion?.let { q ->
        InteractiveQuestionDialog(
            question = q,
            onSubmit = { answers ->
                scope.launch { remote.replyQuestion(q.requestID, answers, rejected = false); activeQuestion = null }
            },
            onDismiss = {
                scope.launch { remote.replyQuestion(q.requestID, emptyList(), rejected = true); activeQuestion = null }
            },
        )
    }

    remote.inspection?.let { state ->
        UsageInspectionDialog(
            state = state,
            onRefresh = { remote.runInspection(state.command, state.title) },
            onSendAsPrompt = {
                remote.dismissInspection()
                remote.edit(state.command)
                scope.launch { remote.send(queue = false, immediate = true) }
            },
            onDismiss = { remote.dismissInspection() },
        )
    }

    if (showRename) {
        var title by rememberSaveable { mutableStateOf(remote.summary.title) }
        AlertDialog(
            onDismissRequest = { showRename = false },
            title = { Text(stringResource(R.string.session_rename_title)) },
            text = { OutlinedTextField(value = title, onValueChange = { title = it }, singleLine = true) },
            confirmButton = { BlueDoneButton("保存") { showRename = false; scope.launch { remote.rename(title) } } },
            dismissButton = { TextButton(onClick = { showRename = false }) { Text("取消") } },
        )
    }

    if (showCloseConfirm) {
        AlertDialog(
            onDismissRequest = { showCloseConfirm = false },
            title = { Text(if (remote.summary.isTerminal) "关闭电脑端终端标签页" else "删除会话") },
            text = {
                Text(
                    if (remote.summary.isTerminal) "将关闭电脑 mtty 中对应的终端标签页，页面内正在运行的进程也会停止。"
                    else "确定永久删除此会话记录吗？",
                )
            },
            confirmButton = {
                Button(
                    colors = ButtonDefaults.buttonColors(containerColor = MaterialTheme.colorScheme.error),
                    onClick = {
                        showCloseConfirm = false
                        scope.launch {
                            val ok = remote.clientAccess().closeOrRemoveSession(remote.summary)
                            if (ok) (onClosed ?: onBack).invoke()
                        }
                    },
                ) { Text(if (remote.summary.isTerminal) "关闭页面" else "永久删除") }
            },
            dismissButton = { TextButton(onClick = { showCloseConfirm = false }) { Text("取消") } },
        )
    }

    if (showSettings) SessionSettingsDialog(remote, remote.clientAccess(), onDismiss = { showSettings = false })

    if (showDiff) {
        LaunchedEffect(Unit) { remote.loadDiff() }
        AlertDialog(
            onDismissRequest = { showDiff = false },
            title = { Text(stringResource(R.string.diff_title)) },
            text = {
                Text(
                    remote.diff?.let { renderDiff(context, it) } ?: stringResource(R.string.diff_loading),
                    fontFamily = FontFamily.Monospace,
                    fontSize = 11.sp,
                )
            },
            confirmButton = { BlueDoneButton("完成") { showDiff = false } },
        )
    }
}

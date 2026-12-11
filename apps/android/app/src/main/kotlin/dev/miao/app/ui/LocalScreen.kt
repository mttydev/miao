package dev.miao.app.ui

import android.Manifest
import android.content.Intent
import android.content.pm.PackageManager
import android.os.Bundle
import android.speech.RecognitionListener
import android.speech.RecognizerIntent
import android.speech.SpeechRecognizer
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.PickVisualMediaRequest
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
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
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import dev.miao.app.local.LocalAgent
import dev.miao.app.local.LocalImages
import dev.miao.app.local.LocalMessage
import dev.miao.core.DictationText
import java.util.Locale
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/**
 * ChatGPT-mobile style local chat surface (iOS #3498, #3591, #3593, #3594, #3595).
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun LocalScreen(
    agent: LocalAgent,
    onOpenDrawer: () -> Unit = {},
    onOpenSettings: () -> Unit = {},
) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val listState = rememberLazyListState()
    var draft by rememberSaveable { mutableStateOf("") }
    var images by remember { mutableStateOf<List<String>>(emptyList()) }
    var showModelConfig by remember { mutableStateOf(false) }
    var speech by remember { mutableStateOf(false) }

    val audioPermission = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { granted ->
        if (granted) speech = true
    }

    val photoPicker = rememberLauncherForActivityResult(
        ActivityResultContracts.PickMultipleVisualMedia(maxItems = 4),
    ) { uris ->
        if (uris.isEmpty()) return@rememberLauncherForActivityResult
        scope.launch {
            val encoded = withContext(Dispatchers.IO) {
                uris.mapNotNull { uri -> LocalImages.encode(context, uri) }
            }
            images = images + encoded
        }
    }

    val messages = agent.messages
    LaunchedEffect(messages.size) {
        if (messages.isNotEmpty()) listState.animateScrollToItem(messages.lastIndex)
    }

    Scaffold(
        topBar = {
            TopAppBar(
                navigationIcon = { TextButton(onClick = onOpenDrawer) { Text("☰") } },
                title = {
                    Column {
                        Text(
                            agent.sessions.firstOrNull { it.id == agent.currentID }?.title?.ifBlank { "miao 本地助手" } ?: "miao 本地助手",
                            fontWeight = FontWeight.SemiBold,
                            maxLines = 1,
                        )
                        Text(
                            if (agent.ready) "${agent.provider.name} · ${agent.provider.model}" else "未配置本地模型",
                            style = MaterialTheme.typography.labelSmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                            maxLines = 1,
                        )
                    }
                },
                actions = {
                    TextButton(onClick = { showModelConfig = true }) { Text("模型") }
                    TextButton(onClick = { agent.newSession() }) { Text("新对话") }
                },
            )
        },
        bottomBar = {
            Surface(tonalElevation = 2.dp) {
                Column(Modifier.padding(10.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    if (images.isNotEmpty()) {
                        Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
                            Text("已附带 ${images.size} 张图片", style = MaterialTheme.typography.labelSmall, color = MiaoBlue)
                            TextButton(onClick = { images = emptyList() }) { Text("清空") }
                        }
                    }
                    OutlinedTextField(
                        value = draft,
                        onValueChange = { draft = it },
                        modifier = Modifier.fillMaxWidth(),
                        placeholder = { Text(if (agent.ready) "向 miao 提问，或让我联网搜索…" else "请先点击右上角「模型」配置 API Key") },
                        shape = RoundedCornerShape(18.dp),
                        maxLines = 6,
                    )
                    Row(
                        Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(6.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        OutlinedButton(
                            onClick = { photoPicker.launch(PickVisualMediaRequest(ActivityResultContracts.PickVisualMedia.ImageOnly)) },
                            contentPadding = PaddingValues(horizontal = 10.dp, vertical = 6.dp),
                        ) { Text("+ 图片", fontSize = 12.sp) }
                        OutlinedButton(
                            onClick = {
                                if (speech) { speech = false; return@OutlinedButton }
                                val granted = context.checkSelfPermission(Manifest.permission.RECORD_AUDIO) == PackageManager.PERMISSION_GRANTED
                                if (granted) speech = true else audioPermission.launch(Manifest.permission.RECORD_AUDIO)
                            },
                            contentPadding = PaddingValues(horizontal = 10.dp, vertical = 6.dp),
                        ) { Text(if (speech) "停止语音" else "语音", fontSize = 12.sp) }
                        Spacer(Modifier.weight(1f))
                        if (agent.busy) {
                            Button(
                                onClick = { agent.stop() },
                                shape = RoundedCornerShape(50),
                                colors = ButtonDefaults.buttonColors(containerColor = MiaoBlue, contentColor = Color.White),
                                contentPadding = PaddingValues(horizontal = 14.dp, vertical = 6.dp),
                            ) { Text("停止", fontSize = 12.sp, fontWeight = FontWeight.SemiBold) }
                        } else {
                            Button(
                                onClick = {
                                    if (!agent.ready) { showModelConfig = true; return@Button }
                                    val text = draft
                                    val imgs = images
                                    draft = ""
                                    images = emptyList()
                                    agent.send(text, imgs)
                                },
                                enabled = draft.isNotBlank() || images.isNotEmpty(),
                                shape = RoundedCornerShape(50),
                                colors = ButtonDefaults.buttonColors(containerColor = MiaoBlue, contentColor = Color.White),
                                contentPadding = PaddingValues(horizontal = 16.dp, vertical = 6.dp),
                            ) { Text("发送", fontSize = 12.sp, fontWeight = FontWeight.SemiBold) }
                        }
                    }
                }
            }
        },
    ) { padding ->
        LazyColumn(
            state = listState,
            modifier = Modifier.fillMaxSize().padding(padding).padding(horizontal = 14.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            agent.error?.let { err ->
                item("local-err") {
                    Surface(shape = RoundedCornerShape(10.dp), color = MaterialTheme.colorScheme.errorContainer) {
                        Row(
                            Modifier.fillMaxWidth().padding(10.dp),
                            horizontalArrangement = Arrangement.SpaceBetween,
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Text(err, color = MaterialTheme.colorScheme.onErrorContainer, modifier = Modifier.weight(1f), style = MaterialTheme.typography.bodySmall)
                            TextButton(onClick = { agent.retryLast() }) { Text("重试") }
                        }
                    }
                }
            }

            if (messages.isEmpty()) {
                item("local-empty") {
                    Column(
                        Modifier.fillMaxWidth().padding(vertical = 56.dp),
                        horizontalAlignment = Alignment.CenterHorizontally,
                        verticalArrangement = Arrangement.spacedBy(12.dp),
                    ) {
                        MiaoCatMark(size = 56.dp)
                        Text("有什么可以帮你？", style = MaterialTheme.typography.titleMedium, fontWeight = FontWeight.SemiBold)
                        Text(
                            "支持联网搜索、抓取网页、读写手机工作区与自定义 MCP 工具。",
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                        if (!agent.ready) {
                            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                                BlueDoneButton("配置本地模型") { showModelConfig = true }
                                OutlinedButton(onClick = onOpenSettings) { Text("前往设置") }
                            }
                        }
                    }
                }
            } else {
                items(messages, key = { it.id }) { msg ->
                    LocalBubble(msg, onRewind = { agent.rewind(msg.id)?.let { draft = it } })
                }
            }
            item("bottom-spacer") { Spacer(Modifier.height(12.dp)) }
        }
    }

    if (speech) {
        LocalSpeechCapture(
            currentDraft = draft,
            onUpdate = { draft = it },
            onDone = { speech = false },
        )
    }

    agent.approval?.let { approval ->
        AlertDialog(
            onDismissRequest = { agent.resolve(false) },
            title = { Text("允许本地工具调用？") },
            text = { Text("${approval.tool}\n\n${approval.detail}") },
            confirmButton = { BlueDoneButton("允许") { agent.resolve(true) } },
            dismissButton = { OutlinedButton(onClick = { agent.resolve(false) }) { Text("拒绝") } },
        )
    }

    agent.pendingQuestion?.let { q ->
        InteractiveQuestionDialog(
            question = q,
            onSubmit = { answers -> agent.resolveQuestion(answers, rejected = false) },
            onDismiss = { agent.resolveQuestion(emptyList(), rejected = true) },
        )
    }

    if (showModelConfig) {
        CardBasedLocalModelConfigDialog(agent = agent, onDismiss = { showModelConfig = false })
    }
}

@Composable
private fun LocalBubble(message: LocalMessage, onRewind: () -> Unit) {
    val isUser = message.role == LocalMessage.Role.User
    Row(
        Modifier.fillMaxWidth(),
        horizontalArrangement = if (isUser) Arrangement.End else Arrangement.Start,
    ) {
        Surface(
            shape = RoundedCornerShape(16.dp),
            color = if (isUser) MaterialTheme.colorScheme.primaryContainer else MaterialTheme.colorScheme.surfaceVariant.copy(alpha = 0.55f),
            modifier = Modifier.fillMaxWidth(if (isUser) 0.85f else 0.96f),
        ) {
            Column(Modifier.padding(12.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                if (message.role == LocalMessage.Role.Tool) {
                    Text(
                        "工具：${message.toolName ?: "tool"}",
                        style = MaterialTheme.typography.labelSmall,
                        color = MiaoBlue,
                    )
                }
                MarkdownMessageView(text = message.text)
                if (isUser) {
                    TextButton(onClick = onRewind, contentPadding = PaddingValues(0.dp)) {
                        Text("撤回并重新编辑", fontSize = 11.sp)
                    }
                }
            }
        }
    }
}

@Composable
private fun LocalSpeechCapture(currentDraft: String, onUpdate: (String) -> Unit, onDone: () -> Unit) {
    val context = LocalContext.current
    val base = remember { currentDraft }
    DisposableEffect(Unit) {
        if (!SpeechRecognizer.isRecognitionAvailable(context)) {
            onDone()
            return@DisposableEffect onDispose {}
        }
        val isZh = Locale.getDefault().language.startsWith("zh")
        val recognizer = SpeechRecognizer.createSpeechRecognizer(context)
        recognizer.setRecognitionListener(
            object : RecognitionListener {
                override fun onReadyForSpeech(params: Bundle?) = Unit
                override fun onBeginningOfSpeech() = Unit
                override fun onRmsChanged(rmsdB: Float) = Unit
                override fun onBufferReceived(buffer: ByteArray?) = Unit
                override fun onEndOfSpeech() = Unit
                override fun onError(error: Int) = onDone()
                override fun onEvent(eventType: Int, params: Bundle?) = Unit
                override fun onPartialResults(partialResults: Bundle?) {
                    val spoken = partialResults?.getStringArrayList(SpeechRecognizer.RESULTS_RECOGNITION)?.firstOrNull() ?: return
                    onUpdate(DictationText.merge(base, DictationText.punctuate(spoken, chinese = isZh)))
                }
                override fun onResults(results: Bundle?) {
                    val spoken = results?.getStringArrayList(SpeechRecognizer.RESULTS_RECOGNITION)?.firstOrNull()
                    if (!spoken.isNullOrBlank()) onUpdate(DictationText.merge(base, DictationText.punctuate(spoken, chinese = isZh)))
                    onDone()
                }
            },
        )
        val intent = Intent(RecognizerIntent.ACTION_RECOGNIZE_SPEECH).apply {
            putExtra(RecognizerIntent.EXTRA_LANGUAGE_MODEL, RecognizerIntent.LANGUAGE_MODEL_FREE_FORM)
            putExtra(RecognizerIntent.EXTRA_PARTIAL_RESULTS, true)
        }
        recognizer.startListening(intent)
        onDispose { recognizer.destroy() }
    }
}

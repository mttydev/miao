package dev.miao.app.ui

import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Bundle
import android.provider.OpenableColumns
import android.speech.RecognitionListener
import android.speech.RecognizerIntent
import android.speech.SpeechRecognizer
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.AssistChip
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import dev.miao.app.ComposerAttachment
import dev.miao.app.InteractiveQuestion
import dev.miao.app.OutboxPrompt
import dev.miao.app.OutboxStatus
import dev.miao.app.QueuedPrompt
import dev.miao.app.R
import dev.miao.app.RemoteSession
import dev.miao.core.DictationText
import dev.miao.core.JsonValue
import dev.miao.core.OperationKind
import dev.miao.core.RemoteMethod
import java.util.Locale
import java.util.UUID
import kotlinx.coroutines.launch

@Composable
internal fun OutboxCard(item: OutboxPrompt, onRetry: () -> Unit, onDismiss: () -> Unit) {
    Surface(
        shape = RoundedCornerShape(12.dp),
        tonalElevation = 1.dp,
        color = if (item.status == OutboxStatus.FAILED) MaterialTheme.colorScheme.errorContainer else MaterialTheme.colorScheme.secondaryContainer,
        modifier = Modifier.fillMaxWidth(),
    ) {
        Column(Modifier.padding(12.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
            Text(
                item.text.ifBlank { "发送 ${item.attachments.size} 个媒体附件" },
                style = MaterialTheme.typography.bodyMedium,
                maxLines = 3,
                overflow = TextOverflow.Ellipsis,
            )
            item.uploadPercent?.let { pct ->
                LinearProgressIndicator(progress = { pct / 100f }, modifier = Modifier.fillMaxWidth())
            }
            item.detail?.let { Text(it, style = MaterialTheme.typography.bodySmall) }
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
internal fun RemoteComposer(
    remote: RemoteSession,
    attachments: List<ComposerAttachment>,
    speechActive: Boolean,
    onPickMedia: () -> Unit,
    onRemoveAttachment: (UUID) -> Unit,
    onSpeech: () -> Unit,
    onSend: (queue: Boolean, immediate: Boolean) -> Unit,
) {
    val execution = remote.pending["execution"]?.takeIf { it["type"]?.string == "running" }
    val scope = rememberCoroutineScope()
    val hasInput = remote.draft.isNotBlank() || attachments.isNotEmpty()

    Surface(tonalElevation = 2.dp) {
        Column(Modifier.padding(10.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            if (attachments.isNotEmpty()) {
                LazyRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    items(attachments, key = { it.id }) { att ->
                        AssistChip(
                            onClick = { onRemoveAttachment(att.id) },
                            label = {
                                Text("${if (att.isVideo) "🎬" else "🖼️"} ${att.name} ✕", maxLines = 1, overflow = TextOverflow.Ellipsis)
                            },
                        )
                    }
                }
            }

            OutlinedTextField(
                value = remote.draft,
                onValueChange = { remote.edit(it) },
                modifier = Modifier.fillMaxWidth(),
                placeholder = { Text(if (remote.summary.isTerminal) "发送指令或输入 / 呼出命令…" else stringResource(R.string.composer_placeholder)) },
                shape = RoundedCornerShape(18.dp),
                maxLines = 6,
            )

            Row(
                Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(6.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                OutlinedButton(onClick = onPickMedia, contentPadding = PaddingValues(horizontal = 10.dp, vertical = 6.dp)) {
                    Text("+ 媒体", fontSize = 12.sp)
                }
                OutlinedButton(onClick = onSpeech, contentPadding = PaddingValues(horizontal = 10.dp, vertical = 6.dp)) {
                    Text(if (speechActive) "停止语音" else "语音", fontSize = 12.sp)
                }
                Spacer(Modifier.weight(1f))
                if (execution != null) {
                    Button(
                        onClick = { scope.launch { remote.interrupt(execution["executionID"]?.string) } },
                        shape = RoundedCornerShape(50),
                        colors = ButtonDefaults.buttonColors(containerColor = MiaoBlue, contentColor = Color.White),
                        contentPadding = PaddingValues(horizontal = 14.dp, vertical = 6.dp),
                    ) { Text("停止", fontSize = 12.sp, fontWeight = FontWeight.SemiBold) }
                }
                if (hasInput) {
                    OutlinedButton(
                        onClick = { onSend(true, false) },
                        contentPadding = PaddingValues(horizontal = 10.dp, vertical = 6.dp),
                    ) { Text("排队", fontSize = 12.sp) }
                    Button(
                        onClick = { onSend(false, execution != null) },
                        shape = RoundedCornerShape(50),
                        colors = ButtonDefaults.buttonColors(containerColor = MiaoBlue, contentColor = Color.White),
                        contentPadding = PaddingValues(horizontal = 14.dp, vertical = 6.dp),
                    ) { Text(if (execution != null) "立即发" else "发送", fontSize = 12.sp, fontWeight = FontWeight.SemiBold) }
                }
            }
        }
    }
}

@Composable
internal fun SpeechCapture(remote: RemoteSession, onDone: () -> Unit) {
    val context = LocalContext.current
    val base = remember { remote.draft }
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
                    remote.edit(DictationText.merge(base, DictationText.punctuate(spoken, chinese = isZh)))
                }
                override fun onResults(results: Bundle?) {
                    val spoken = results?.getStringArrayList(SpeechRecognizer.RESULTS_RECOGNITION)?.firstOrNull()
                    if (!spoken.isNullOrBlank()) {
                        remote.edit(DictationText.merge(base, DictationText.punctuate(spoken, chinese = isZh)))
                    }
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

@Composable
internal fun MessageCard(message: Map<String, JsonValue>) {
    val type = message["type"]?.string ?: return
    when (type) {
        "user" -> Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.End) {
            Surface(
                shape = RoundedCornerShape(16.dp),
                color = MaterialTheme.colorScheme.primaryContainer,
                modifier = Modifier.fillMaxWidth(0.86f),
            ) {
                MarkdownMessageView(text = message["text"]?.string.orEmpty(), modifier = Modifier.padding(12.dp))
            }
        }
        "assistant" -> {
            val content = message["content"]?.array ?: emptyList()
            val textParts = content.mapNotNull { part ->
                when (part["type"]?.string) {
                    "text" -> part["text"]?.string
                    "tool" -> {
                        val name = part["name"]?.string ?: "tool"
                        val status = part["state"]?.get("status"]?.string ?: ""
                        "val suffix = if (status.isNotEmpty()) " · $status" else ""
                        "`[$name$suffix]`""
                    }
                    else -> null
                }
            }
            val combined = textParts.joinToString("\n\n").ifBlank { message["text"]?.string.orEmpty() }
            if (combined.isNotBlank()) {
                Surface(shape = RoundedCornerShape(14.dp), tonalElevation = 1.dp, modifier = Modifier.fillMaxWidth()) {
                    MarkdownMessageView(text = combined, modifier = Modifier.padding(12.dp))
                }
            }
        }
        "shell" -> Surface(
            shape = RoundedCornerShape(10.dp),
            color = MaterialTheme.colorScheme.surfaceVariant.copy(alpha = 0.6f),
            modifier = Modifier.fillMaxWidth(),
        ) {
            MarkdownMessageView(
                text = "```sh\n${message["command"]?.string.orEmpty()}\n${message["output"]?.string.orEmpty()}\n```",
                modifier = Modifier.padding(10.dp),
            )
        }
        else -> {
            val summary = message["text"]?.string ?: message["summary"]?.string ?: ""
            if (summary.isNotBlank()) {
                Text(summary, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
            }
        }
    }
}

@Composable
internal fun PendingCard(remote: RemoteSession, onOpenQuestion: (InteractiveQuestion) -> Unit) {
    val scope = rememberCoroutineScope()
    val permissions = remote.pendingPermissions()
    val questions = remote.pendingQuestions()
    if (permissions.isEmpty() && questions.isEmpty()) return

    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
        for (perm in permissions) {
            val id = perm["id"]?.string ?: continue
            val action = perm["action"]?.string ?: "执行操作"
            Surface(shape = RoundedCornerShape(12.dp), color = MaterialTheme.colorScheme.tertiaryContainer, modifier = Modifier.fillMaxWidth()) {
                Column(Modifier.padding(12.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    Text("权限确认：$action", fontWeight = FontWeight.SemiBold)
                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        BlueDoneButton("允许一次") {
                            scope.launch {
                                remote.reply(
                                    RemoteMethod.PermissionReply,
                                    OperationKind.PermissionReply,
                                    JsonValue.obj("requestID" to JsonValue.of(id), "reply" to JsonValue.of("once")),
                                )
                            }
                        }
                        OutlinedButton(onClick = {
                            scope.launch {
                                remote.reply(
                                    RemoteMethod.PermissionReply,
                                    OperationKind.PermissionReply,
                                    JsonValue.obj("requestID" to JsonValue.of(id), "reply" to JsonValue.of("reject")),
                                )
                            }
                        }) { Text("拒绝") }
                    }
                }
            }
        }
        for (q in questions) {
            Surface(
                shape = RoundedCornerShape(12.dp),
                color = MiaoBlue.copy(alpha = 0.1f),
                modifier = Modifier.fillMaxWidth().clickable { onOpenQuestion(q) },
            ) {
                Row(
                    Modifier.padding(12.dp),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Column(Modifier.weight(1f)) {
                        Text(q.items.firstOrNull()?.header?.ifBlank { "等待回答问题" } ?: "等待回答问题", fontWeight = FontWeight.SemiBold, color = MiaoBlue)
                        Text(q.items.firstOrNull()?.question.orEmpty(), style = MaterialTheme.typography.bodySmall, maxLines = 2, overflow = TextOverflow.Ellipsis)
                    }
                    BlueDoneButton("去回答") { onOpenQuestion(q) }
                }
            }
        }
    }
}

@Composable
internal fun QueuedList(prompts: List<QueuedPrompt>) {
    if (prompts.isEmpty()) return
    Surface(color = MaterialTheme.colorScheme.surfaceVariant.copy(alpha = 0.6f), modifier = Modifier.fillMaxWidth()) {
        Column(Modifier.padding(horizontal = 12.dp, vertical = 6.dp), verticalArrangement = Arrangement.spacedBy(2.dp)) {
            Text("已排队（${prompts.size}）", style = MaterialTheme.typography.labelSmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
            for (p in prompts) {
                Text("• ${p.text}", style = MaterialTheme.typography.bodySmall, maxLines = 1, overflow = TextOverflow.Ellipsis)
            }
        }
    }
}

internal fun readAttachment(context: Context, uri: Uri): ComposerAttachment? {
    val cr = context.contentResolver
    val mime = cr.getType(uri) ?: "application/octet-stream"
    val isVideo = mime.startsWith("video/")
    var name = if (isVideo) "video.mp4" else "photo.jpg"
    cr.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use { cursor ->
        if (cursor.moveToFirst()) {
            val idx = cursor.getColumnIndex(OpenableColumns.DISPLAY_NAME)
            if (idx >= 0) cursor.getString(idx)?.takeIf { it.isNotBlank() }?.let { name = it }
        }
    }
    val bytes = cr.openInputStream(uri)?.use { it.readBytes() } ?: return null
    return ComposerAttachment(name = name, mimeType = mime, bytes = bytes, isVideo = isVideo)
}

fun renderValue(value: JsonValue): String = when (value) {
    is JsonValue.Str -> value.value
    is JsonValue.Number -> value.token
    is JsonValue.Bool -> value.value.toString()
    else -> value.toString()
}

internal fun renderDiff(context: Context, value: JsonValue): String {
    val files = value["files"]?.array ?: value["data"]?.array ?: return context.getString(R.string.diff_empty)
    if (files.isEmpty()) return context.getString(R.string.diff_empty)
    return files.joinToString("\n\n") { f ->
        val path = f["path"]?.string ?: f["file"]?.string ?: "(file)"
        val patch = f["patch"]?.string ?: f["diff"]?.string ?: ""
        "--- $path ---\n$patch"
    }
}

internal fun transcriptMarkdown(context: Context, messages: List<Map<String, JsonValue>>): String =
    messages.mapNotNull { m ->
        when (m["type"]?.string) {
            "user" -> "### User\n${m["text"]?.string.orEmpty()}"
            "assistant" -> {
                val body = (m["content"]?.array ?: emptyList())
                    .mapNotNull { if (it["type"]?.string == "text") it["text"]?.string else null }
                    .joinToString("\n\n")
                if (body.isBlank()) null else "### Assistant\n$body"
            }
            else -> null
        }
    }.joinToString("\n\n---\n\n").ifBlank { context.getString(R.string.app_name) }

package dev.miao.app.ui

import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.RepeatMode
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Checkbox
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.RadioButton
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import dev.miao.app.InteractiveQuestion
import dev.miao.app.R

fun copyToClipboard(context: Context, label: String, text: String): Boolean {
    // Android Binder IPC enforces a ~1 MB transaction limit (UTF-16 = 2 bytes/char).
    if (text.length > 200_000) return false
    val cm = context.getSystemService(Context.CLIPBOARD_SERVICE) as? ClipboardManager ?: return false
    return runCatching {
        cm.setPrimaryClip(ClipData.newPlainText(label, text))
        true
    }.getOrDefault(false)
}

@Composable
fun BlueDoneButton(
    label: String = "完成",
    enabled: Boolean = true,
    modifier: Modifier = Modifier,
    onClick: () -> Unit,
) {
    Button(
        onClick = onClick,
        enabled = enabled,
        modifier = modifier,
        shape = RoundedCornerShape(14.dp),
        colors = ButtonDefaults.buttonColors(
            containerColor = MiaoBlue,
            contentColor = Color.White,
        ),
        contentPadding = PaddingValues(horizontal = 16.dp, vertical = 6.dp),
    ) {
        Text(label, fontWeight = FontWeight.SemiBold, fontSize = 13.sp)
    }
}

/**
 * Animated website top-hat cat mark beside the sidebar wordmark, matching iOS #3599.
 */
@Composable
fun MiaoCatMark(size: Dp = 32.dp, modifier: Modifier = Modifier) {
    val dark = when (ThemePrefs.appearance) {
        AppearanceMode.DARK -> true
        AppearanceMode.LIGHT -> false
        AppearanceMode.SYSTEM -> isSystemInDarkTheme()
    }
    val transition = rememberInfiniteTransition(label = "miao-cat")
    val glance by transition.animateFloat(
        initialValue = -1f,
        targetValue = 1f,
        animationSpec = infiniteRepeatable(
            animation = tween(durationMillis = 2300, easing = LinearEasing),
            repeatMode = RepeatMode.Reverse,
        ),
        label = "pupil-glance",
    )
    val earTilt by transition.animateFloat(
        initialValue = -2.5f,
        targetValue = 2.5f,
        animationSpec = infiniteRepeatable(
            animation = tween(durationMillis = 2800, easing = LinearEasing),
            repeatMode = RepeatMode.Reverse,
        ),
        label = "ear-tilt",
    )
    val pupilColor = if (dark) Color(0xFFF3F3EF) else Color(0xFF131317)

    Box(modifier.size(size)) {
        Image(
            painter = painterResource(if (dark) R.drawable.cat_ear_l_dark else R.drawable.cat_ear_l),
            contentDescription = null,
            modifier = Modifier.fillMaxSize().graphicsLayer { rotationZ = earTilt },
        )
        Image(
            painter = painterResource(if (dark) R.drawable.cat_ear_r_dark else R.drawable.cat_ear_r),
            contentDescription = null,
            modifier = Modifier.fillMaxSize().graphicsLayer { rotationZ = -earTilt },
        )
        Image(
            painter = painterResource(if (dark) R.drawable.cat_head_dark else R.drawable.cat_head),
            contentDescription = null,
            modifier = Modifier.fillMaxSize(),
        )
        Image(
            painter = painterResource(if (dark) R.drawable.cat_hat_dark else R.drawable.cat_hat),
            contentDescription = null,
            modifier = Modifier.fillMaxSize(),
        )
        Image(
            painter = painterResource(if (dark) R.drawable.cat_smile_dark else R.drawable.cat_smile),
            contentDescription = null,
            modifier = Modifier.fillMaxSize(),
        )
        Canvas(Modifier.fillMaxSize()) {
            val sx = this.size.width / 512f
            val sy = this.size.height / 512f
            val dx = glance * 7f * sx
            drawCircle(color = pupilColor, radius = 12f * sx, center = Offset(226f * sx + dx, 292.5f * sy))
            drawCircle(color = pupilColor, radius = 12.5f * sx, center = Offset(300.5f * sx + dx, 279f * sy))
        }
    }
}

private sealed class MdBlock {
    data class Heading(val level: Int, val text: String) : MdBlock()
    data class Code(val lang: String, val code: String) : MdBlock()
    data class Quote(val text: String) : MdBlock()
    data class Bullet(val marker: String, val text: String) : MdBlock()
    data class Paragraph(val text: String) : MdBlock()
}

private fun parseMarkdownBlocks(raw: String): List<MdBlock> {
    val lines = raw.replace("\r\n", "\n").split("\n")
    val out = mutableListOf<MdBlock>()
    var i = 0
    while (i < lines.size) {
        val line = lines[i]
        val trimmed = line.trim()
        if (trimmed.isEmpty()) {
            i++
            continue
        }
        if (trimmed.startsWith("```")) {
            val lang = trimmed.removePrefix("```").trim()
            val sb = StringBuilder()
            i++
            while (i < lines.size && !lines[i].trim().startsWith("```")) {
                if (sb.isNotEmpty()) sb.append('\n')
                sb.append(lines[i])
                i++
            }
            if (i < lines.size) i++
            out += MdBlock.Code(lang, sb.toString())
            continue
        }
        val heading = Regex("^(#{1,4})\\s+(.+)$").find(trimmed)
        if (heading != null) {
            out += MdBlock.Heading(heading.groupValues[1].length, heading.groupValues[2])
            i++
            continue
        }
        if (trimmed.startsWith(">")) {
            out += MdBlock.Quote(trimmed.removePrefix(">").trim())
            i++
            continue
        }
        val bullet = Regex("^([-*•]|\\d+\\.)\\s+(.+)$").find(trimmed)
        if (bullet != null) {
            out += MdBlock.Bullet(bullet.groupValues[1], bullet.groupValues[2])
            i++
            continue
        }
        val para = StringBuilder(line)
        i++
        while (i < lines.size) {
            val next = lines[i].trim()
            if (next.isEmpty() || next.startsWith("```") || next.startsWith("#") || next.startsWith(">") ||
                Regex("^([-*•]|\\d+\\.)\\s+").containsMatchIn(next)
            ) break
            para.append('\n').append(lines[i])
            i++
        }
        out += MdBlock.Paragraph(para.toString())
    }
    return out
}

@Composable
private fun inlineMarkdown(text: String) = buildAnnotatedString {
    val codeBg = MaterialTheme.colorScheme.surfaceVariant
    var i = 0
    while (i < text.length) {
        when {
            text.startsWith("**", i) -> {
                val end = text.indexOf("**", i + 2)
                if (end > i + 2) {
                    withStyle(SpanStyle(fontWeight = FontWeight.Bold)) { append(text.substring(i + 2, end)) }
                    i = end + 2
                } else {
                    append("**")
                    i += 2
                }
            }
            text[i] == '`' -> {
                val end = text.indexOf('`', i + 1)
                if (end > i + 1) {
                    withStyle(SpanStyle(fontFamily = FontFamily.Monospace, background = codeBg)) {
                        append(" ${text.substring(i + 1, end)} ")
                    }
                    i = end + 1
                } else {
                    append('`')
                    i++
                }
            }
            text[i] == '*' && !text.startsWith("**", i) -> {
                val end = text.indexOf('*', i + 1)
                if (end > i + 1) {
                    withStyle(SpanStyle(fontStyle = FontStyle.Italic)) { append(text.substring(i + 1, end)) }
                    i = end + 1
                } else {
                    append('*')
                    i++
                }
            }
            else -> {
                append(text[i])
                i++
            }
        }
    }
}

/**
 * Rich Markdown message content with double-tap inline text selection (iOS #3593)
 * and one-tap code/message copy + selectable text sheet (iOS #3569).
 */
@Composable
fun MarkdownMessageView(
    text: String,
    modifier: Modifier = Modifier,
    showActions: Boolean = true,
) {
    val context = LocalContext.current
    var inlineSelectable by remember(text) { mutableStateOf(false) }
    var showSelectSheet by remember { mutableStateOf(false) }
    var copied by remember { mutableStateOf(false) }
    val blocks = remember(text) { parseMarkdownBlocks(text) }

    val content: @Composable () -> Unit = {
        Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
            for (block in blocks) {
                when (block) {
                    is MdBlock.Heading -> Text(
                        text = inlineMarkdown(block.text),
                        style = when (block.level) {
                            1 -> MaterialTheme.typography.titleMedium
                            2 -> MaterialTheme.typography.titleSmall
                            else -> MaterialTheme.typography.bodyLarge
                        },
                        fontWeight = FontWeight.SemiBold,
                    )
                    is MdBlock.Code -> Surface(
                        shape = RoundedCornerShape(8.dp),
                        color = MaterialTheme.colorScheme.surfaceVariant.copy(alpha = 0.65f),
                        modifier = Modifier.fillMaxWidth(),
                    ) {
                        Column(Modifier.padding(10.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                            Row(
                                Modifier.fillMaxWidth(),
                                horizontalArrangement = Arrangement.SpaceBetween,
                                verticalAlignment = Alignment.CenterVertically,
                            ) {
                                Text(
                                    block.lang.ifEmpty { "code" },
                                    style = MaterialTheme.typography.labelSmall,
                                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                                )
                                Text(
                                    "复制",
                                    style = MaterialTheme.typography.labelSmall,
                                    color = MiaoBlue,
                                    modifier = Modifier.clickable { copyToClipboard(context, "code", block.code) },
                                )
                            }
                            Text(
                                text = block.code,
                                fontFamily = FontFamily.Monospace,
                                fontSize = 12.sp,
                                lineHeight = 17.sp,
                            )
                        }
                    }
                    is MdBlock.Quote -> Row(
                        Modifier
                            .fillMaxWidth()
                            .background(MaterialTheme.colorScheme.surfaceVariant.copy(alpha = 0.35f), RoundedCornerShape(4.dp))
                            .padding(horizontal = 10.dp, vertical = 6.dp),
                    ) {
                        Text(inlineMarkdown(block.text), style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
                    }
                    is MdBlock.Bullet -> Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                        Text(if (block.marker in listOf("-", "*")) "•" else block.marker, fontWeight = FontWeight.Bold)
                        Text(inlineMarkdown(block.text), style = MaterialTheme.typography.bodyMedium)
                    }
                    is MdBlock.Paragraph -> Text(inlineMarkdown(block.text), style = MaterialTheme.typography.bodyMedium)
                }
            }
        }
    }

    Column(
        modifier = modifier.pointerInput(text) {
            detectTapGestures(onDoubleTap = { inlineSelectable = !inlineSelectable })
        },
        verticalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        if (inlineSelectable) {
            Surface(
                shape = RoundedCornerShape(8.dp),
                color = MiaoBlue.copy(alpha = 0.08f),
                modifier = Modifier.fillMaxWidth().border(1.dp, MiaoBlue.copy(alpha = 0.35f), RoundedCornerShape(8.dp)),
            ) {
                Column(Modifier.padding(8.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                    Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween, verticalAlignment = Alignment.CenterVertically) {
                        Text("已开启自由选字（双击退出）", style = MaterialTheme.typography.labelSmall, color = MiaoBlue)
                        Text(
                            "完成",
                            style = MaterialTheme.typography.labelSmall,
                            color = MiaoBlue,
                            fontWeight = FontWeight.SemiBold,
                            modifier = Modifier.clickable { inlineSelectable = false },
                        )
                    }
                    SelectionContainer { content() }
                }
            }
        } else {
            content()
        }

        if (showActions && text.isNotBlank()) {
            Row(horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically) {
                Text(
                    if (copied) "已复制" else "复制",
                    style = MaterialTheme.typography.labelSmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    modifier = Modifier.clickable {
                        copyToClipboard(context, "message", text)
                        copied = true
                    },
                )
                Text(
                    "选择文本",
                    style = MaterialTheme.typography.labelSmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    modifier = Modifier.clickable { showSelectSheet = true },
                )
            }
        }
    }

    if (showSelectSheet) {
        AlertDialog(
            onDismissRequest = { showSelectSheet = false },
            title = { Text("选择文本") },
            text = {
                SelectionContainer {
                    Column(Modifier.verticalScroll(rememberScrollState())) {
                        Text(text, style = MaterialTheme.typography.bodyMedium)
                    }
                }
            },
            confirmButton = {
                BlueDoneButton("完成") { showSelectSheet = false }
            },
            dismissButton = {
                TextButton(onClick = { copyToClipboard(context, "message", text); showSelectSheet = false }) {
                    Text("复制全部")
                }
            },
        )
    }
}

/**
 * Unified interactive question dialog for both remote and local sessions (iOS #3594, #3595):
 * supports single-select, multi-select checkboxes, and selectable custom answer with submit feedback.
 */
@Composable
fun InteractiveQuestionDialog(
    question: InteractiveQuestion,
    onSubmit: (answers: List<List<String>>) -> Unit,
    onDismiss: () -> Unit,
) {
    val selectedByIndex = remember(question.requestID) { mutableStateMapOf<Int, Set<String>>() }
    val customEnabledByIndex = remember(question.requestID) { mutableStateMapOf<Int, Boolean>() }
    val customTextByIndex = remember(question.requestID) { mutableStateMapOf<Int, String>() }
    var submitting by remember(question.requestID) { mutableStateOf(false) }

    AlertDialog(
        onDismissRequest = { if (!submitting) onDismiss() },
        title = {
            Text(
                question.items.firstOrNull()?.header?.takeIf { it.isNotBlank() } ?: "需要你的确认",
                fontWeight = FontWeight.SemiBold,
            )
        },
        text = {
            Column(
                Modifier.verticalScroll(rememberScrollState()),
                verticalArrangement = Arrangement.spacedBy(16.dp),
            ) {
                question.items.forEachIndexed { qIndex, item ->
                    val chosen = selectedByIndex[qIndex] ?: emptySet()
                    val customChecked = customEnabledByIndex[qIndex] ?: false
                    val customText = customTextByIndex[qIndex] ?: ""

                    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                        if (question.items.size > 1 && item.header.isNotBlank()) {
                            Text(item.header, style = MaterialTheme.typography.labelMedium, color = MiaoBlue)
                        }
                        Text(item.question, style = MaterialTheme.typography.bodyMedium, fontWeight = FontWeight.Medium)
                        Text(
                            if (item.multiple) "可多选，也可勾选并输入自定义回答" else "请选择一项，或选择自定义回答",
                            style = MaterialTheme.typography.labelSmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                        for (opt in item.options) {
                            val isSelected = chosen.contains(opt.label)
                            Surface(
                                shape = RoundedCornerShape(10.dp),
                                color = if (isSelected) MiaoBlue.copy(alpha = 0.1f) else MaterialTheme.colorScheme.surfaceVariant.copy(alpha = 0.45f),
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .border(
                                        1.dp,
                                        if (isSelected) MiaoBlue else Color.Transparent,
                                        RoundedCornerShape(10.dp),
                                    )
                                    .clickable {
                                        if (item.multiple) {
                                            selectedByIndex[qIndex] = if (isSelected) chosen - opt.label else chosen + opt.label
                                        } else {
                                            selectedByIndex[qIndex] = setOf(opt.label)
                                            customEnabledByIndex[qIndex] = false
                                        }
                                    },
                            ) {
                                Row(
                                    Modifier.padding(horizontal = 10.dp, vertical = 8.dp),
                                    verticalAlignment = Alignment.CenterVertically,
                                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                                ) {
                                    if (item.multiple) {
                                        Checkbox(checked = isSelected, onCheckedChange = null)
                                    } else {
                                        RadioButton(selected = isSelected, onClick = null)
                                    }
                                    Column {
                                        Text(opt.label, style = MaterialTheme.typography.bodyMedium, fontWeight = FontWeight.Medium)
                                        if (opt.description.isNotBlank()) {
                                            Text(opt.description, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                                        }
                                    }
                                }
                            }
                        }

                        // Selectable custom answer option
                        Surface(
                            shape = RoundedCornerShape(10.dp),
                            color = if (customChecked) MiaoBlue.copy(alpha = 0.1f) else MaterialTheme.colorScheme.surfaceVariant.copy(alpha = 0.35f),
                            modifier = Modifier
                                .fillMaxWidth()
                                .border(1.dp, if (customChecked) MiaoBlue else Color.Transparent, RoundedCornerShape(10.dp))
                                .clickable {
                                    val next = !customChecked
                                    customEnabledByIndex[qIndex] = next
                                    if (!item.multiple && next) selectedByIndex[qIndex] = emptySet()
                                },
                        ) {
                            Column(Modifier.padding(10.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                                    if (item.multiple) {
                                        Checkbox(checked = customChecked, onCheckedChange = null)
                                    } else {
                                        RadioButton(selected = customChecked, onClick = null)
                                    }
                                    Text("自定义回答", style = MaterialTheme.typography.bodyMedium)
                                }
                                if (customChecked) {
                                    OutlinedTextField(
                                        value = customText,
                                        onValueChange = { customTextByIndex[qIndex] = it },
                                        placeholder = { Text("输入你的回答…") },
                                        modifier = Modifier.fillMaxWidth(),
                                        maxLines = 4,
                                    )
                                }
                            }
                        }
                    }
                    if (qIndex < question.items.lastIndex) HorizontalDivider()
                }
            }
        },
        confirmButton = {
            BlueDoneButton(if (submitting) "提交中…" else "提交回答", enabled = !submitting) {
                val answers = question.items.indices.map { idx ->
                    val list = (selectedByIndex[idx] ?: emptySet()).toMutableList()
                    val custom = (customTextByIndex[idx] ?: "").trim()
                    if ((customEnabledByIndex[idx] == true) && custom.isNotEmpty()) {
                        list += custom
                    }
                    list
                }
                if (answers.all { it.isEmpty() }) return@BlueDoneButton
                submitting = true
                onSubmit(answers)
            }
        },
        dismissButton = {
            OutlinedButton(enabled = !submitting, onClick = onDismiss) { Text("取消") }
        },
    )
}

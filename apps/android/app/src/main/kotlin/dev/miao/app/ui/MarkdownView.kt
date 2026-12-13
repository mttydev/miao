package dev.miao.app.ui

import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.net.Uri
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
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Build
import androidx.compose.material.icons.rounded.Check
import androidx.compose.material.icons.rounded.ChevronRight
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material.icons.rounded.ContentCopy
import androidx.compose.material.icons.rounded.ExpandMore
import androidx.compose.material.icons.rounded.FormatListBulleted
import androidx.compose.material.icons.rounded.Psychology
import androidx.compose.material.icons.rounded.SelectAll
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.LinkAnnotation
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.TextLinkStyles
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.withLink
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import kotlinx.coroutines.delay


@Composable
fun FloatingChatTopBar(
    title: String,
    onOpenDrawer: () -> Unit,
    applyStatusBarPadding: Boolean = true,
    trailingActions: @Composable RowScope.() -> Unit,
) {
    val palette = LocalMiaoPalette.current
    Surface(
        color = palette.canvas,
        modifier = Modifier.fillMaxWidth(),
    ) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .let { if (applyStatusBarPadding) it.statusBarsPadding() else it }
                .padding(horizontal = 12.dp, vertical = 8.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            Surface(
                shape = CircleShape,
                color = palette.chromeSurface,
                border = BorderStroke(0.75.dp, palette.hairline),
                modifier = Modifier.size(40.dp).clip(CircleShape).clickable(onClick = onOpenDrawer),
            ) {
                Box(contentAlignment = Alignment.Center) {
                    Icon(
                        imageVector = Icons.Rounded.FormatListBulleted,
                        contentDescription = "打开侧栏",
                        tint = palette.accent,
                        modifier = Modifier.size(20.dp),
                    )
                }
            }

            Text(
                text = title.ifBlank { "新对话" },
                color = palette.primaryText,
                fontSize = 17.sp,
                fontWeight = FontWeight.SemiBold,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier.weight(1f),
            )

            Surface(
                shape = RoundedCornerShape(20.dp),
                color = palette.chromeSurface,
                border = BorderStroke(0.75.dp, palette.hairline),
            ) {
                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    modifier = Modifier.height(40.dp).padding(horizontal = 4.dp),
                    content = trailingActions,
                )
            }
        }
    }
}

@Composable
fun TopBarPillIcon(
    icon: ImageVector,
    contentDescription: String,
    onClick: () -> Unit,
    tint: Color = LocalMiaoPalette.current.accent,
) {
    Box(
        contentAlignment = Alignment.Center,
        modifier = Modifier
            .size(34.dp)
            .clip(CircleShape)
            .clickable(onClick = onClick),
    ) {
        Icon(
            imageVector = icon,
            contentDescription = contentDescription,
            tint = tint,
            modifier = Modifier.size(20.dp),
        )
    }
}

@Composable
fun ChatMessageBubble(
    isUser: Boolean,
    text: String,
    modifier: Modifier = Modifier,
    headerContent: (@Composable () -> Unit)? = null,
    footerInsideContent: (@Composable () -> Unit)? = null,
    footerMeta: String? = null,
    showActions: Boolean = !isUser && text.isNotBlank(),
    isTerminalScreen: Boolean = false,
    onOpenSelectSheet: ((String) -> Unit)? = null,
    onOpenFileLink: ((String) -> Unit)? = null,
) {
    val palette = LocalMiaoPalette.current
    val context = LocalContext.current
    var inlineSelectable by remember(text) { mutableStateOf(false) }
    var copied by remember { mutableStateOf(false) }

    LaunchedEffect(copied) {
        if (copied) {
            delay(1600)
            copied = false
        }
    }

    val bubbleShape = if (isUser) {
        RoundedCornerShape(topStart = 20.dp, topEnd = 20.dp, bottomStart = 20.dp, bottomEnd = 6.dp)
    } else {
        RoundedCornerShape(topStart = 20.dp, topEnd = 20.dp, bottomStart = 6.dp, bottomEnd = 20.dp)
    }

    val isRawTerminalSnapshot = !isUser && isTerminalScreen && !text.startsWith("已进入 mtty 终端")

    Column(
        modifier = modifier.fillMaxWidth(),
        horizontalAlignment = if (isUser) Alignment.End else Alignment.Start,
    ) {
        Surface(
            shape = bubbleShape,
            color = if (isUser) palette.userBubble else palette.assistantBubble,
            modifier = Modifier
                .then(
                    if (isRawTerminalSnapshot) Modifier.fillMaxWidth(0.97f)
                    else Modifier.widthIn(max = if (isUser) 300.dp else 340.dp),
                )
                .pointerInput(text, isUser) {
                    detectTapGestures(
                        onDoubleTap = {
                            if (!isUser && text.isNotBlank()) {
                                inlineSelectable = !inlineSelectable
                            }
                        },
                    )
                },
        ) {
            Column(
                modifier = Modifier.padding(horizontal = 14.dp, vertical = 10.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                headerContent?.invoke()
                if (text.isNotBlank()) {
                    when {
                        isUser -> {
                            Text(
                                text = text,
                                color = Color.White,
                                fontSize = 15.5.sp,
                                lineHeight = 22.sp,
                            )
                        }
                        isRawTerminalSnapshot -> {
                            Box(modifier = Modifier.horizontalScroll(rememberScrollState())) {
                                SelectionContainer {
                                    Text(
                                        text = text,
                                        color = palette.primaryText,
                                        fontFamily = FontFamily.Monospace,
                                        fontSize = 12.sp,
                                        lineHeight = 17.sp,
                                        softWrap = false,
                                    )
                                }
                            }
                        }
                        isTerminalScreen -> {
                            Text(
                                text = text,
                                color = palette.primaryText,
                                fontSize = 14.5.sp,
                                lineHeight = 21.sp,
                            )
                        }
                        inlineSelectable -> {
                            Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                                SelectionContainer {
                                    MarkdownContent(
                                        text = text,
                                        textColor = palette.primaryText,
                                        onOpenFileLink = onOpenFileLink,
                                    )
                                }
                                Row(
                                    modifier = Modifier.fillMaxWidth(),
                                    horizontalArrangement = Arrangement.SpaceBetween,
                                    verticalAlignment = Alignment.CenterVertically,
                                ) {
                                    Text("已开启划词选择（双击退出）", fontSize = 11.sp, color = palette.accent)
                                    Text(
                                        "完成",
                                        fontSize = 11.sp,
                                        fontWeight = FontWeight.SemiBold,
                                        color = palette.accent,
                                        modifier = Modifier.clickable { inlineSelectable = false },
                                    )
                                }
                            }
                        }
                        else -> {
                            MarkdownContent(
                                text = text,
                                textColor = palette.primaryText,
                                onOpenFileLink = onOpenFileLink,
                            )
                        }
                    }
                }
                footerInsideContent?.invoke()
            }
        }

        if (showActions || !footerMeta.isNullOrBlank()) {
            Row(
                modifier = Modifier.padding(top = 5.dp, start = 4.dp, end = 4.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(14.dp),
            ) {
                if (showActions) {
                    Row(
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(4.dp),
                        modifier = Modifier
                            .clip(RoundedCornerShape(6.dp))
                            .clickable {
                                copyToClipboard(context, "miao", text)
                                copied = true
                            }
                            .padding(horizontal = 4.dp, vertical = 2.dp),
                    ) {
                        Icon(
                            imageVector = if (copied) Icons.Rounded.Check else Icons.Rounded.ContentCopy,
                            contentDescription = "复制",
                            tint = if (copied) MiaoGreen else palette.secondaryText,
                            modifier = Modifier.size(14.dp),
                        )
                        Text(
                            text = if (copied) "已复制" else "复制",
                            fontSize = 12.sp,
                            color = if (copied) MiaoGreen else palette.secondaryText,
                        )
                    }

                    Row(
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(4.dp),
                        modifier = Modifier
                            .clip(RoundedCornerShape(6.dp))
                            .clickable {
                                if (onOpenSelectSheet != null) onOpenSelectSheet(text)
                                else inlineSelectable = true
                            }
                            .padding(horizontal = 4.dp, vertical = 2.dp),
                    ) {
                        Icon(
                            imageVector = Icons.Rounded.SelectAll,
                            contentDescription = "选择文本",
                            tint = palette.secondaryText,
                            modifier = Modifier.size(14.dp),
                        )
                        Text(
                            text = "选择文本",
                            fontSize = 12.sp,
                            color = palette.secondaryText,
                        )
                    }
                }
                if (!footerMeta.isNullOrBlank()) {
                    Text(
                        text = footerMeta,
                        fontSize = 11.sp,
                        color = palette.tertiaryText,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
            }
        }
    }
}

@Composable
fun TypingDotsBubble(label: String? = null) {
    val palette = LocalMiaoPalette.current
    val transition = rememberInfiniteTransition(label = "typingDots")
    val phase by transition.animateFloat(
        initialValue = 0f,
        targetValue = 3f,
        animationSpec = infiniteRepeatable(
            animation = tween(durationMillis = 1050, easing = LinearEasing),
            repeatMode = RepeatMode.Restart,
        ),
        label = "dotPhase",
    )

    Surface(
        shape = RoundedCornerShape(topStart = 20.dp, topEnd = 20.dp, bottomStart = 6.dp, bottomEnd = 20.dp),
        color = palette.assistantBubble,
    ) {
        Row(
            modifier = Modifier.padding(horizontal = 14.dp, vertical = 12.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            for (i in 0 until 3) {
                val dist = kotlin.math.abs(phase - i).coerceAtMost(3f - kotlin.math.abs(phase - i))
                val alpha = (1f - (dist / 1.2f)).coerceIn(0.28f, 1f)
                Box(
                    modifier = Modifier
                        .size(7.dp)
                        .alpha(alpha)
                        .background(palette.secondaryText, CircleShape),
                )
            }
            if (!label.isNullOrBlank()) {
                Spacer(Modifier.width(4.dp))
                Text(
                    text = label,
                    fontSize = 12.5.sp,
                    color = palette.secondaryText,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
        }
    }
}

@Composable
fun CollapsibleThinkingCard(text: String) {
    val palette = LocalMiaoPalette.current
    var expanded by remember { mutableStateOf(false) }
    val clean = text.trim()
    if (clean.isEmpty()) return

    Surface(
        shape = RoundedCornerShape(12.dp),
        color = palette.subtleFill,
        modifier = Modifier.fillMaxWidth().clip(RoundedCornerShape(12.dp)).clickable { expanded = !expanded },
    ) {
        Column(Modifier.padding(horizontal = 10.dp, vertical = 8.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                Icon(Icons.Rounded.Psychology, contentDescription = null, tint = palette.secondaryText, modifier = Modifier.size(15.dp))
                Text(
                    text = if (expanded) "思考过程" else "思考过程 · ${clean.lines().firstOrNull()?.take(36) ?: ""}",
                    fontSize = 12.sp,
                    fontWeight = FontWeight.Medium,
                    color = palette.secondaryText,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.weight(1f),
                )
                Icon(
                    imageVector = if (expanded) Icons.Rounded.ExpandMore else Icons.Rounded.ChevronRight,
                    contentDescription = null,
                    tint = palette.tertiaryText,
                    modifier = Modifier.size(16.dp),
                )
            }
            AnimatedVisibility(visible = expanded) {
                Text(
                    text = clean,
                    fontSize = 12.5.sp,
                    lineHeight = 18.sp,
                    color = palette.secondaryText,
                )
            }
        }
    }
}

@Composable
fun CollapsibleToolCard(title: String, detail: String, status: String? = null) {
    val palette = LocalMiaoPalette.current
    var expanded by remember { mutableStateOf(false) }
    val statusColor = when (status?.lowercase()) {
        "error", "failed" -> MiaoRed
        "running", "pending" -> MiaoBlue
        else -> MiaoGreen
    }

    Surface(
        shape = RoundedCornerShape(12.dp),
        color = palette.subtleFill,
        modifier = Modifier.fillMaxWidth().clip(RoundedCornerShape(12.dp)).clickable {
            if (detail.isNotBlank()) expanded = !expanded
        },
    ) {
        Column(Modifier.padding(horizontal = 10.dp, vertical = 8.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                Icon(Icons.Rounded.Build, contentDescription = null, tint = statusColor, modifier = Modifier.size(14.dp))
                Text(
                    text = title,
                    fontSize = 12.5.sp,
                    fontWeight = FontWeight.Medium,
                    color = palette.primaryText,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.weight(1f),
                )
                if (!status.isNullOrBlank()) {
                    Text(status, fontSize = 11.sp, color = statusColor)
                }
                if (detail.isNotBlank()) {
                    Icon(
                        imageVector = if (expanded) Icons.Rounded.ExpandMore else Icons.Rounded.ChevronRight,
                        contentDescription = null,
                        tint = palette.tertiaryText,
                        modifier = Modifier.size(16.dp),
                    )
                }
            }
            AnimatedVisibility(visible = expanded && detail.isNotBlank()) {
                Text(
                    text = detail.take(1600),
                    fontFamily = FontFamily.Monospace,
                    fontSize = 11.5.sp,
                    lineHeight = 16.sp,
                    color = palette.secondaryText,
                )
            }
        }
    }
}

@Composable
fun SelectableTextModal(text: String, onDismiss: () -> Unit) {
    val palette = LocalMiaoPalette.current
    val context = LocalContext.current
    var copied by remember { mutableStateOf(false) }
    LaunchedEffect(copied) {
        if (copied) {
            delay(1500)
            copied = false
        }
    }
    Dialog(
        onDismissRequest = onDismiss,
        properties = DialogProperties(usePlatformDefaultWidth = false),
    ) {
        Surface(color = palette.canvas, modifier = Modifier.fillMaxSize()) {
            Column(Modifier.fillMaxSize().statusBarsPadding()) {
                Row(
                    modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 12.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.SpaceBetween,
                ) {
                    Text("选择文本", fontSize = 17.sp, fontWeight = FontWeight.SemiBold, color = palette.primaryText)
                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
                        Surface(
                            shape = RoundedCornerShape(16.dp),
                            color = palette.subtleFill,
                            modifier = Modifier.clip(RoundedCornerShape(16.dp)).clickable {
                                copyToClipboard(context, "miao", text)
                                copied = true
                            },
                        ) {
                            Row(
                                Modifier.padding(horizontal = 12.dp, vertical = 6.dp),
                                verticalAlignment = Alignment.CenterVertically,
                                horizontalArrangement = Arrangement.spacedBy(4.dp),
                            ) {
                                Icon(
                                    if (copied) Icons.Rounded.Check else Icons.Rounded.ContentCopy,
                                    contentDescription = null,
                                    tint = if (copied) MiaoGreen else palette.accent,
                                    modifier = Modifier.size(14.dp),
                                )
                                Text(if (copied) "已复制全部" else "复制全部", fontSize = 13.sp, color = if (copied) MiaoGreen else palette.accent)
                            }
                        }
                        IconButton(onClick = onDismiss) {
                            Icon(Icons.Rounded.Close, contentDescription = "关闭", tint = palette.secondaryText)
                        }
                    }
                }
                HorizontalDivider(color = palette.hairline)
                SelectionContainer {
                    Text(
                        text = text,
                        color = palette.primaryText,
                        fontSize = 15.5.sp,
                        lineHeight = 24.sp,
                        modifier = Modifier
                            .fillMaxSize()
                            .verticalScroll(rememberScrollState())
                            .padding(16.dp),
                    )
                }
            }
        }
    }
}

private sealed class RichMdBlock {
    data class Heading(val level: Int, val text: String) : RichMdBlock()
    data class Code(val lang: String, val code: String) : RichMdBlock()
    data class Quote(val text: String) : RichMdBlock()
    data class Bullet(val marker: String, val text: String) : RichMdBlock()
    data object Divider : RichMdBlock()
    data class Paragraph(val text: String) : RichMdBlock()
}

private fun parseMarkdownBlocks(raw: String): List<RichMdBlock> {
    val lines = raw.replace("\r\n", "\n").split("\n")
    val blocks = mutableListOf<RichMdBlock>()
    val para = mutableListOf<String>()
    var i = 0

    fun flushPara() {
        if (para.isNotEmpty()) {
            blocks.add(RichMdBlock.Paragraph(para.joinToString("\n")))
            para.clear()
        }
    }

    while (i < lines.size) {
        val line = lines[i]
        val trimmed = line.trim()
        when {
            trimmed.startsWith("```") -> {
                flushPara()
                val lang = trimmed.removePrefix("```").trim()
                val codeLines = mutableListOf<String>()
                i += 1
                while (i < lines.size && !lines[i].trim().startsWith("```")) {
                    codeLines.add(lines[i])
                    i += 1
                }
                blocks.add(RichMdBlock.Code(lang, codeLines.joinToString("\n")))
            }
            trimmed.isEmpty() -> flushPara()
            trimmed == "---" || trimmed == "***" || trimmed == "___" -> {
                flushPara()
                blocks.add(RichMdBlock.Divider)
            }
            trimmed.startsWith("### ") -> {
                flushPara()
                blocks.add(RichMdBlock.Heading(3, trimmed.removePrefix("### ").trim()))
            }
            trimmed.startsWith("## ") -> {
                flushPara()
                blocks.add(RichMdBlock.Heading(2, trimmed.removePrefix("## ").trim()))
            }
            trimmed.startsWith("# ") -> {
                flushPara()
                blocks.add(RichMdBlock.Heading(1, trimmed.removePrefix("# ").trim()))
            }
            trimmed.startsWith("> ") -> {
                flushPara()
                blocks.add(RichMdBlock.Quote(trimmed.removePrefix("> ").trim()))
            }
            trimmed.startsWith("- ") || trimmed.startsWith("* ") || trimmed.startsWith("• ") -> {
                flushPara()
                blocks.add(RichMdBlock.Bullet("•", trimmed.substring(2).trim()))
            }
            Regex("^\\d+[.)]\\s+").containsMatchIn(trimmed) -> {
                flushPara()
                val m = Regex("^(\\d+[.)])\\s+(.+)$").find(trimmed)
                if (m != null) {
                    blocks.add(RichMdBlock.Bullet(m.groupValues[1], m.groupValues[2]))
                } else {
                    para.add(line)
                }
            }
            else -> para.add(line)
        }
        i += 1
    }
    flushPara()
    return blocks
}

private fun parseInlineMarkdown(
    text: String,
    codeBg: Color,
    accent: Color,
    onLinkClick: ((String) -> Unit)? = null,
): AnnotatedString = buildAnnotatedString {
    var i = 0
    val n = text.length
    while (i < n) {
        when {
            text.startsWith("**", i) -> {
                val end = text.indexOf("**", i + 2)
                if (end > i + 2) {
                    pushStyle(SpanStyle(fontWeight = FontWeight.Bold))
                    append(text.substring(i + 2, end))
                    pop()
                    i = end + 2
                } else {
                    append('*'); i += 1
                }
            }
            text.startsWith("~~", i) -> {
                val end = text.indexOf("~~", i + 2)
                if (end > i + 2) {
                    pushStyle(SpanStyle(textDecoration = TextDecoration.LineThrough))
                    append(text.substring(i + 2, end))
                    pop()
                    i = end + 2
                } else {
                    append('~'); i += 1
                }
            }
            text[i] == '`' -> {
                val end = text.indexOf('`', i + 1)
                if (end > i + 1) {
                    pushStyle(
                        SpanStyle(
                            fontFamily = FontFamily.Monospace,
                            fontSize = 13.5.sp,
                            background = codeBg,
                        ),
                    )
                    append(" ${text.substring(i + 1, end)} ")
                    pop()
                    i = end + 1
                } else {
                    append('`'); i += 1
                }
            }
            text[i] == '[' -> {
                val closeBracket = text.indexOf(']', i + 1)
                val closeParen = if (closeBracket > i + 1 && closeBracket + 1 < n && text[closeBracket + 1] == '(') {
                    text.indexOf(')', closeBracket + 2)
                } else -1
                if (closeParen > closeBracket + 2) {
                    val label = text.substring(i + 1, closeBracket)
                    val targetUrl = text.substring(closeBracket + 2, closeParen).trim()
                    val linkStyle = SpanStyle(color = accent, textDecoration = TextDecoration.Underline)
                    if (onLinkClick != null && targetUrl.isNotEmpty()) {
                        withLink(
                            LinkAnnotation.Clickable(
                                tag = targetUrl,
                                styles = TextLinkStyles(style = linkStyle),
                                linkInteractionListener = { onLinkClick(targetUrl) },
                            ),
                        ) {
                            append(label)
                        }
                    } else {
                        pushStyle(linkStyle)
                        append(label)
                        pop()
                    }
                    i = closeParen + 1
                } else {
                    append('['); i += 1
                }
            }
            text[i] == '*' && i + 1 < n && text[i + 1] != ' ' -> {
                val end = text.indexOf('*', i + 1)
                if (end > i + 1) {
                    pushStyle(SpanStyle(fontStyle = FontStyle.Italic))
                    append(text.substring(i + 1, end))
                    pop()
                    i = end + 1
                } else {
                    append('*'); i += 1
                }
            }
            else -> {
                append(text[i])
                i += 1
            }
        }
    }
}

@Composable
fun MarkdownContent(
    text: String,
    textColor: Color,
    onOpenFileLink: ((String) -> Unit)? = null,
) {
    val palette = LocalMiaoPalette.current
    val context = LocalContext.current
    val blocks = remember(text) { parseMarkdownBlocks(text) }
    val inlineCodeBg = if (palette.isDark) Color(0x28FFFFFF) else Color(0x14000000)
    val handleLink: (String) -> Unit = { url ->
        if (url.startsWith("file://", ignoreCase = true)) {
            onOpenFileLink?.invoke(dev.miao.app.parseFileUrlToRemotePath(url))
        } else if (url.startsWith("http://", ignoreCase = true) || url.startsWith("https://", ignoreCase = true)) {
            runCatching {
                context.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(url)).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
            }
        }
    }

    Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
        for (block in blocks) {
            when (block) {
                is RichMdBlock.Heading -> {
                    val size = when (block.level) {
                        1 -> 18.sp
                        2 -> 16.5.sp
                        else -> 15.5.sp
                    }
                    Text(
                        text = parseInlineMarkdown(block.text, inlineCodeBg, palette.accent, handleLink),
                        color = textColor,
                        fontSize = size,
                        fontWeight = FontWeight.Bold,
                        lineHeight = (size.value + 6f).sp,
                    )
                }
                is RichMdBlock.Code -> {
                    var copied by remember(block.code) { mutableStateOf(false) }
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
                        Column {
                            Row(
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .background(palette.codeHeaderBackground)
                                    .padding(horizontal = 10.dp, vertical = 6.dp),
                                horizontalArrangement = Arrangement.SpaceBetween,
                                verticalAlignment = Alignment.CenterVertically,
                            ) {
                                Text(
                                    text = block.lang.ifBlank { "code" },
                                    fontSize = 11.sp,
                                    fontFamily = FontFamily.Monospace,
                                    color = Color(0xFFAEAEB2),
                                )
                                Row(
                                    verticalAlignment = Alignment.CenterVertically,
                                    horizontalArrangement = Arrangement.spacedBy(4.dp),
                                    modifier = Modifier
                                        .clip(RoundedCornerShape(6.dp))
                                        .clickable {
                                            copyToClipboard(context, "code", block.code)
                                            copied = true
                                        }
                                        .padding(horizontal = 4.dp, vertical = 2.dp),
                                ) {
                                    Icon(
                                        imageVector = if (copied) Icons.Rounded.Check else Icons.Rounded.ContentCopy,
                                        contentDescription = "复制代码",
                                        tint = if (copied) MiaoGreen else Color(0xFFD1D1D6),
                                        modifier = Modifier.size(13.dp),
                                    )
                                    Text(
                                        text = if (copied) "已复制" else "复制",
                                        fontSize = 11.sp,
                                        color = if (copied) MiaoGreen else Color(0xFFD1D1D6),
                                    )
                                }
                            }
                            Text(
                                text = block.code,
                                color = Color(0xFFF2F2F7),
                                fontFamily = FontFamily.Monospace,
                                fontSize = 12.5.sp,
                                lineHeight = 18.sp,
                                modifier = Modifier
                                    .horizontalScroll(rememberScrollState())
                                    .padding(10.dp),
                            )
                        }
                    }
                }
                is RichMdBlock.Quote -> {
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .background(palette.subtleFill, RoundedCornerShape(8.dp))
                            .padding(horizontal = 10.dp, vertical = 6.dp),
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        Box(Modifier.width(3.dp).height(18.dp).background(palette.accent, CircleShape))
                        Text(
                            text = parseInlineMarkdown(block.text, inlineCodeBg, palette.accent, handleLink),
                            color = palette.secondaryText,
                            fontSize = 14.5.sp,
                            lineHeight = 20.sp,
                        )
                    }
                }
                is RichMdBlock.Bullet -> {
                    Row(horizontalArrangement = Arrangement.spacedBy(6.dp), verticalAlignment = Alignment.Top) {
                        Text(
                            text = block.marker,
                            color = palette.secondaryText,
                            fontSize = 15.sp,
                            fontWeight = FontWeight.SemiBold,
                            lineHeight = 22.sp,
                        )
                        Text(
                            text = parseInlineMarkdown(block.text, inlineCodeBg, palette.accent, handleLink),
                            color = textColor,
                            fontSize = 15.sp,
                            lineHeight = 22.sp,
                            modifier = Modifier.weight(1f),
                        )
                    }
                }
                RichMdBlock.Divider -> HorizontalDivider(color = palette.hairline, modifier = Modifier.padding(vertical = 2.dp))
                is RichMdBlock.Paragraph -> {
                    Text(
                        text = parseInlineMarkdown(block.text, inlineCodeBg, palette.accent, handleLink),
                        color = textColor,
                        fontSize = 15.5.sp,
                        lineHeight = 22.5.sp,
                    )
                }
            }
        }
    }
}

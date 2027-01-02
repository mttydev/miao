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
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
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
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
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
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.TextUnit
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.withContext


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
fun PricingWindowBadge(
    compact: Boolean = true,
) {
    var nowMs by remember { mutableStateOf(System.currentTimeMillis()) }
    var showDetail by remember { mutableStateOf(false) }
    LaunchedEffect(Unit) {
        while (true) {
            kotlinx.coroutines.delay(30_000L)
            nowMs = System.currentTimeMillis()
        }
    }
    val window = remember(nowMs) { dev.miao.core.MiaoPricingWindow.current(nowMs) }
    val tint = if (window.isPeak) MiaoOrange else MiaoGreen

    Surface(
        shape = RoundedCornerShape(999.dp),
        color = tint.copy(alpha = 0.14f),
        modifier = Modifier
            .padding(horizontal = if (compact) 3.dp else 0.dp)
            .clip(RoundedCornerShape(999.dp))
            .clickable { showDetail = true },
    ) {
        Row(
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(4.dp),
            modifier = Modifier.padding(
                horizontal = if (compact) 7.dp else 8.dp,
                vertical = 3.dp,
            ),
        ) {
            Box(
                modifier = Modifier
                    .size(5.dp)
                    .background(tint, CircleShape),
            )
            Text(
                text = if (compact) window.shortLabel else window.badgeLabel,
                color = tint,
                fontSize = 11.sp,
                fontWeight = FontWeight.SemiBold,
                maxLines = 1,
                softWrap = false,
            )
        }
    }

    if (showDetail) {
        AlertDialog(
            onDismissRequest = { showDetail = false },
            title = { Text(if (window.isPeak) "当前：峰时计费" else "当前：谷时半价") },
            text = {
                Text("${window.rateSummary}\n${window.nextChangeText}\n\n${window.scheduleNote}")
            },
            confirmButton = {
                TextButton(onClick = { showDetail = false }) { Text("知道了") }
            },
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
    footerTimeMs: Long? = null,
    showActions: Boolean = !isUser && text.isNotBlank(),
    isTerminalScreen: Boolean = false,
    onOpenSelectSheet: ((String) -> Unit)? = null,
    onOpenFileLink: ((String) -> Unit)? = null,
    isStreaming: Boolean = false,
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
                .then(
                    if (!isUser && text.isNotBlank()) {
                        Modifier.pointerInput(text) {
                            detectTapGestures(
                                onDoubleTap = { inlineSelectable = !inlineSelectable },
                            )
                        }
                    } else {
                        Modifier
                    },
                ),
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
                        isStreaming -> {
                            StreamingMarkdownView(
                                text = text,
                                textColor = palette.primaryText,
                                onOpenFileLink = onOpenFileLink,
                            )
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

        if (showActions || !footerMeta.isNullOrBlank() || footerTimeMs != null) {
            Row(
                modifier = Modifier.padding(top = 5.dp, start = 4.dp, end = 4.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(14.dp),
            ) {
                footerTimeMs?.let { ms ->
                    MessageTime.compact(ms)?.let { stamp ->
                        Text(text = stamp, fontSize = 11.sp, color = palette.tertiaryText)
                    }
                }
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

private enum class TableAlign {
    LEFT,
    CENTER,
    RIGHT,
}

private sealed class RichMdBlock {
    data class Heading(val level: Int, val text: String) : RichMdBlock()
    data class Code(val lang: String, val code: String) : RichMdBlock()
    data class DisplayMath(val latex: String) : RichMdBlock()
    data class Table(
        val headers: List<String>,
        val alignments: List<TableAlign>,
        val rows: List<List<String>>,
    ) : RichMdBlock()
    data class Quote(val text: String) : RichMdBlock()
    data class Bullet(val marker: String, val text: String) : RichMdBlock()
    data object Divider : RichMdBlock()
    data class Paragraph(val text: String) : RichMdBlock()
}

private val ORDERED_LIST_PREFIX_REGEX = Regex("^\\d+[.)]\\s+")
private val ORDERED_LIST_ITEM_REGEX = Regex("^(\\d+[.)])\\s+(.+)$")
private val TABLE_SEP_CELL_REGEX = Regex("^:?-{1,}:?$")
private val ESCAPABLE_INLINE_CHARS = setOf('$', '*', '~', '`', '[', ']', '\\')

private data class FenceOpen(
    val char: Char,
    val count: Int,
    val info: String,
)

private fun parseFenceLine(line: String): FenceOpen? {
    var spaces = 0
    while (spaces < line.length && spaces < 4 && line[spaces] == ' ') spaces += 1
    if (spaces > 3 || spaces >= line.length) return null
    val ch = line[spaces]
    if (ch != '`' && ch != '~') return null
    var run = 0
    while (spaces + run < line.length && line[spaces + run] == ch) run += 1
    if (run < 3) return null
    val rest = line.substring(spaces + run)
    if (ch == '`' && rest.contains('`')) return null
    return FenceOpen(ch, run, rest.trim())
}

private fun isClosingFenceLine(line: String, fenceChar: Char, fenceCount: Int): Boolean {
    var spaces = 0
    while (spaces < line.length && spaces < 4 && line[spaces] == ' ') spaces += 1
    if (spaces > 3 || spaces >= line.length || line[spaces] != fenceChar) return false
    var run = 0
    while (spaces + run < line.length && line[spaces + run] == fenceChar) run += 1
    if (run < fenceCount) return false
    return line.substring(spaces + run).isBlank()
}

private fun splitTableCells(line: String): List<String> {
    val trimmed = line.trim()
    val start = if (trimmed.startsWith('|')) 1 else 0
    val end = if (trimmed.length > start && trimmed.endsWith('|') && !trimmed.endsWith("\\|")) {
        trimmed.length - 1
    } else {
        trimmed.length
    }
    val inner = trimmed.substring(start, end)
    val cells = mutableListOf<String>()
    val current = StringBuilder()
    var i = 0
    val n = inner.length
    var inBackticks = 0
    var inInlineMath = false

    while (i < n) {
        val c = inner[i]
        if (c == '\\' && i + 1 < n && inner[i + 1] == '|') {
            current.append('|')
            i += 2
            continue
        }
        if (c == '`') {
            var j = i
            while (j < n && inner[j] == '`') j += 1
            val run = j - i
            if (inBackticks == 0) {
                if (MathMarkdownParser.hasMatchingBacktickRun(inner, j, run)) inBackticks = run
            } else if (run == inBackticks) {
                inBackticks = 0
            }
            current.append(inner, i, j)
            i = j
            continue
        }
        if (inBackticks == 0 && c == '$' && (i == 0 || inner[i - 1] != '\\')) {
            inInlineMath = !inInlineMath
            current.append(c)
            i += 1
            continue
        }
        if (c == '|' && inBackticks == 0 && !inInlineMath) {
            cells.add(current.toString().trim())
            current.setLength(0)
            i += 1
            continue
        }
        current.append(c)
        i += 1
    }
    cells.add(current.toString().trim())
    return cells
}

private fun parseTableAlignments(separatorLine: String): List<TableAlign>? {
    val trimmed = separatorLine.trim()
    if (!trimmed.contains('|') || !trimmed.contains('-')) return null
    val rawCells = splitTableCells(trimmed)
    if (rawCells.isEmpty()) return null
    val aligns = ArrayList<TableAlign>(rawCells.size)
    for (cell in rawCells) {
        val t = cell.trim()
        if (!TABLE_SEP_CELL_REGEX.matches(t)) return null
        val startsColon = t.startsWith(':')
        val endsColon = t.endsWith(':')
        aligns.add(
            when {
                startsColon && endsColon -> TableAlign.CENTER
                endsColon -> TableAlign.RIGHT
                else -> TableAlign.LEFT
            },
        )
    }
    return aligns
}

private fun parseMarkdownBlocksWithMath(raw: String): List<RichMdBlock> {
    val segments = MathMarkdownParser.splitSegments(raw)
    val result = mutableListOf<RichMdBlock>()
    for (segment in segments) {
        when (segment) {
            is MathMarkdownSegment.DisplayMath -> result.add(RichMdBlock.DisplayMath(segment.latex))
            is MathMarkdownSegment.Markdown -> result.addAll(parseMarkdownBlocks(segment.text))
        }
    }
    return result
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
        val fence = parseFenceLine(line)
        val tableAligns = if (fence == null && trimmed.contains('|') && i + 1 < lines.size) {
            parseTableAlignments(lines[i + 1])
        } else {
            null
        }

        when {
            fence != null -> {
                flushPara()
                val codeLines = mutableListOf<String>()
                i += 1
                while (i < lines.size && !isClosingFenceLine(lines[i], fence.char, fence.count)) {
                    codeLines.add(lines[i])
                    i += 1
                }
                blocks.add(RichMdBlock.Code(fence.info, codeLines.joinToString("\n")))
            }
            tableAligns != null -> {
                flushPara()
                val rawHeaders = splitTableCells(line)
                val colCount = maxOf(rawHeaders.size, tableAligns.size)
                val headers = List(colCount) { idx -> rawHeaders.getOrElse(idx) { "" } }
                val alignments = List(colCount) { idx -> tableAligns.getOrElse(idx) { TableAlign.LEFT } }
                val rows = mutableListOf<List<String>>()
                i += 2
                while (i < lines.size) {
                    val rowLine = lines[i]
                    val rowTrimmed = rowLine.trim()
                    if (rowTrimmed.isEmpty() || !rowTrimmed.contains('|') || parseFenceLine(rowLine) != null) {
                        break
                    }
                    val rawRow = splitTableCells(rowLine)
                    rows.add(List(colCount) { idx -> rawRow.getOrElse(idx) { "" } })
                    i += 1
                }
                blocks.add(RichMdBlock.Table(headers, alignments, rows))
                continue
            }
            trimmed.isEmpty() -> flushPara()
            trimmed == "---" || trimmed == "***" || trimmed == "___" -> {
                flushPara()
                blocks.add(RichMdBlock.Divider)
            }
            trimmed.startsWith("#### ") -> {
                flushPara()
                blocks.add(RichMdBlock.Heading(4, trimmed.removePrefix("#### ").trim()))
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
            ORDERED_LIST_PREFIX_REGEX.containsMatchIn(trimmed) -> {
                flushPara()
                val m = ORDERED_LIST_ITEM_REGEX.find(trimmed)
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
    textColor: Color,
    baseFontSize: TextUnit,
    codeBg: Color,
    accent: Color,
    onLinkClick: ((String) -> Unit)? = null,
): AnnotatedString = buildAnnotatedString {
    appendInlineMarkdown(
        text = text,
        textColor = textColor,
        baseFontSize = baseFontSize,
        codeBg = codeBg,
        accent = accent,
        onLinkClick = onLinkClick,
        depth = 0,
    )
}

private fun AnnotatedString.Builder.appendInlineMarkdown(
    text: String,
    textColor: Color,
    baseFontSize: TextUnit,
    codeBg: Color,
    accent: Color,
    onLinkClick: ((String) -> Unit)?,
    depth: Int,
) {
    var i = 0
    val n = text.length
    val inlineCodeSize = if (baseFontSize.isSp) (baseFontSize.value - 1.5f).coerceAtLeast(11.5f).sp else 13.5.sp

    while (i < n) {
        // Escaped punctuation (including \$ so currency/escaped dollar never opens math)
        if (text[i] == '\\' && i + 1 < n && text[i + 1] in ESCAPABLE_INLINE_CHARS) {
            append(text[i + 1])
            i += 2
            continue
        }

        // Inline code spans (single or multi-backtick runs) take priority over math and emphasis
        if (text[i] == '`') {
            var j = i
            while (j < n && text[j] == '`') j += 1
            val run = j - i
            val closeIdx = findClosingBackticksOnLine(text, j, run)
            if (closeIdx != null && closeIdx > j) {
                val codeContent = text.substring(j, closeIdx)
                pushStyle(
                    SpanStyle(
                        fontFamily = FontFamily.Monospace,
                        fontSize = inlineCodeSize,
                        background = codeBg,
                    ),
                )
                append(" $codeContent ")
                pop()
                i = closeIdx + run
                continue
            }
            append(text.substring(i, j))
            i = j
            continue
        }

        // Inline LaTeX math: \( ... \) and $ ... $
        val mathMatch = MathMarkdownParser.findInlineMathAt(text, i)
        if (mathMatch != null) {
            append(renderInlineMathAnnotated(mathMatch.latex, textColor, baseFontSize))
            i = mathMatch.endIndexExclusive
            continue
        }

        when {
            text.startsWith("**", i) -> {
                val end = text.indexOf("**", i + 2)
                if (end > i + 2) {
                    pushStyle(SpanStyle(fontWeight = FontWeight.Bold))
                    val inner = text.substring(i + 2, end)
                    if (depth < 4) {
                        appendInlineMarkdown(inner, textColor, baseFontSize, codeBg, accent, onLinkClick, depth + 1)
                    } else {
                        append(inner)
                    }
                    pop()
                    i = end + 2
                } else {
                    append('*')
                    i += 1
                }
            }
            text.startsWith("~~", i) -> {
                val end = text.indexOf("~~", i + 2)
                if (end > i + 2) {
                    pushStyle(SpanStyle(textDecoration = TextDecoration.LineThrough))
                    val inner = text.substring(i + 2, end)
                    if (depth < 4) {
                        appendInlineMarkdown(inner, textColor, baseFontSize, codeBg, accent, onLinkClick, depth + 1)
                    } else {
                        append(inner)
                    }
                    pop()
                    i = end + 2
                } else {
                    append('~')
                    i += 1
                }
            }
            text[i] == '[' -> {
                val closeBracket = text.indexOf(']', i + 1)
                val parsedDest = if (closeBracket > i + 1 && closeBracket + 1 < n && text[closeBracket + 1] == '(') {
                    dev.miao.app.findMarkdownLinkDestination(text, closeBracket + 1)
                } else null
                if (parsedDest != null) {
                    val label = text.substring(i + 1, closeBracket)
                    val (targetUrl, closeParen) = parsedDest
                    val linkStyle = SpanStyle(color = accent, textDecoration = TextDecoration.Underline)
                    if (onLinkClick != null && targetUrl.isNotEmpty()) {
                        withLink(
                            LinkAnnotation.Clickable(
                                tag = targetUrl,
                                styles = TextLinkStyles(style = linkStyle),
                                linkInteractionListener = { onLinkClick(targetUrl) },
                            ),
                        ) {
                            if (depth < 4) {
                                appendInlineMarkdown(label, accent, baseFontSize, codeBg, accent, null, depth + 1)
                            } else {
                                append(label)
                            }
                        }
                    } else {
                        pushStyle(linkStyle)
                        append(label)
                        pop()
                    }
                    i = closeParen + 1
                } else {
                    append('[')
                    i += 1
                }
            }
            text[i] == '*' && i + 1 < n && text[i + 1] != ' ' && text[i + 1] != '*' -> {
                val end = text.indexOf('*', i + 1)
                if (end > i + 1) {
                    pushStyle(SpanStyle(fontStyle = FontStyle.Italic))
                    val inner = text.substring(i + 1, end)
                    if (depth < 4) {
                        appendInlineMarkdown(inner, textColor, baseFontSize, codeBg, accent, onLinkClick, depth + 1)
                    } else {
                        append(inner)
                    }
                    pop()
                    i = end + 1
                } else {
                    append('*')
                    i += 1
                }
            }
            else -> {
                append(text[i])
                i += 1
            }
        }
    }
}

private fun findClosingBackticksOnLine(text: String, start: Int, run: Int): Int? {
    var k = start
    val n = text.length
    while (k < n) {
        when (text[k]) {
            '`' -> {
                var m = k
                while (m < n && text[m] == '`') m += 1
                if (m - k == run) return k
                k = m
            }
            '\n' -> return null
            else -> k += 1
        }
    }
    return null
}

/**
 * Splits an actively streaming Markdown buffer into immutable, append-only
 * settled chunks (~600+ chars at safe blank-line boundaries outside fenced
 * code blocks, display math `$$`/`\[...\]`, and Markdown tables) plus a
 * lightweight growing live tail. Ported from iOS #3668.
 */
fun splitForStreaming(
    text: String,
    targetChunkChars: Int = 600,
    hardLineBreakChars: Int = 900,
): Pair<List<String>, String> {
    if (text.length <= targetChunkChars) {
        return emptyList<String>() to text
    }

    val lines = text.replace("\r\n", "\n").split("\n")
    val settled = mutableListOf<String>()
    val buffer = mutableListOf<String>()
    var bufferChars = 0
    var activeFenceChar: Char? = null
    var activeFenceCount = 0
    var activeMathDelimiter: String? = null

    fun hasRemainingContent(afterIdx: Int): Boolean {
        for (j in (afterIdx + 1) until lines.size) {
            if (lines[j].isNotBlank()) return true
        }
        return false
    }

    for (idx in lines.indices) {
        val line = lines[idx]
        var isOpeningFence = false
        var nextFenceChar = activeFenceChar
        var nextFenceCount = activeFenceCount

        val currentFence = activeFenceChar
        if (currentFence != null) {
            if (isClosingFenceLine(line, currentFence, activeFenceCount)) {
                nextFenceChar = null
                nextFenceCount = 0
            }
        } else {
            val opened = parseFenceLine(line)
            if (opened != null) {
                isOpeningFence = true
                nextFenceChar = opened.char
                nextFenceCount = opened.count
            }
        }

        val inMathBeforeLine = activeMathDelimiter != null
        val nextMathDelimiter = if (activeFenceChar == null && !isOpeningFence) {
            MathMarkdownParser.updateDisplayMathState(line, activeMathDelimiter)
        } else {
            activeMathDelimiter
        }
        val inDisplayMath = inMathBeforeLine || nextMathDelimiter != null

        val trimmed = line.trim()
        val isBlank = trimmed.isEmpty()
        val isTableLine = trimmed.startsWith('|')
        val nextIsTable = (idx + 1 < lines.size) && lines[idx + 1].trim().startsWith('|')
        val prevIsTable = buffer.isNotEmpty() && buffer.last().trim().startsWith('|')

        // 1) Preferred split: blank line outside fences, display math, and tables.
        if (activeFenceChar == null && !isOpeningFence && !inDisplayMath && isBlank &&
            !nextIsTable && !prevIsTable && bufferChars >= targetChunkChars && hasRemainingContent(idx)
        ) {
            val joined = buffer.joinToString("\n").trim()
            if (joined.isNotEmpty()) {
                settled.add(joined)
            }
            buffer.clear()
            bufferChars = 0
            activeMathDelimiter = nextMathDelimiter
            continue
        }

        // 2) Fallback split for single-newline prose (e.g. long CJK paragraphs without blank lines).
        if (activeFenceChar == null && !isOpeningFence && !inDisplayMath &&
            !isTableLine && !prevIsTable && bufferChars >= hardLineBreakChars
        ) {
            val joined = buffer.joinToString("\n").trim()
            if (joined.isNotEmpty()) {
                settled.add(joined)
            }
            buffer.clear()
            bufferChars = 0
        }

        buffer.add(line)
        bufferChars += line.length + 1
        activeFenceChar = nextFenceChar
        activeFenceCount = nextFenceCount
        activeMathDelimiter = nextMathDelimiter
    }

    val liveTail = buffer.joinToString("\n").trim('\n', '\r')
    return settled to liveTail
}

@Composable
fun MarkdownView(
    text: String,
    modifier: Modifier = Modifier,
    textColor: Color = MaterialTheme.colorScheme.onSurface,
    onOpenFileLink: ((String) -> Unit)? = null,
) {
    MarkdownContentInternal(
        text = text,
        textColor = textColor,
        modifier = modifier,
        onOpenFileLink = onOpenFileLink,
    )
}

@Composable
fun StreamingMarkdownView(
    text: String,
    modifier: Modifier = Modifier,
    textColor: Color = MaterialTheme.colorScheme.onSurface,
    onOpenFileLink: ((String) -> Unit)? = null,
) {
    val (settledChunks, liveTail) = remember(text) { splitForStreaming(text) }
    Column(
        modifier = modifier,
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        settledChunks.forEachIndexed { index, chunk ->
            key(index) {
                MarkdownView(
                    text = chunk,
                    textColor = textColor,
                    onOpenFileLink = onOpenFileLink,
                )
            }
        }
        if (liveTail.isNotEmpty()) {
            MarkdownView(
                text = liveTail,
                textColor = textColor,
                onOpenFileLink = onOpenFileLink,
            )
        }
    }
}

@Composable
fun MarkdownContent(
    text: String,
    textColor: Color,
    onOpenFileLink: ((String) -> Unit)? = null,
) {
    MarkdownContentInternal(
        text = text,
        textColor = textColor,
        modifier = Modifier,
        onOpenFileLink = onOpenFileLink,
    )
}

@Composable
private fun MarkdownContentInternal(
    text: String,
    textColor: Color,
    modifier: Modifier,
    onOpenFileLink: ((String) -> Unit)? = null,
) {
    val palette = LocalMiaoPalette.current
    val context = LocalContext.current
    val blocks = remember(text) { parseMarkdownBlocksWithMath(text) }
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

    Column(
        modifier = modifier,
        verticalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        for (block in blocks) {
            RenderRichMdBlock(
                block = block,
                textColor = textColor,
                inlineCodeBg = inlineCodeBg,
                handleLink = handleLink,
            )
        }
    }
}

/**
 * Virtualized Markdown viewer for full-file preview dialogs.
 *
 * Avoids wrapping long documents (such as 50 KB+ novels or reports) in a single
 * clipped `Surface` inside `Column.verticalScroll`, which exceeds Android HWUI's
 * GPU max-texture height and renders completely blank white on devices like Kirin/Mali.
 */
@Composable
fun LazyMarkdownDocument(
    text: String,
    textColor: Color,
    modifier: Modifier = Modifier,
    onOpenFileLink: ((String) -> Unit)? = null,
) {
    val palette = LocalMiaoPalette.current
    val context = LocalContext.current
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

    var blocks by remember(text) { mutableStateOf<List<RichMdBlock>?>(null) }
    LaunchedEffect(text) {
        blocks = withContext(Dispatchers.Default) {
            splitOversizedMarkdownBlocks(parseMarkdownBlocksWithMath(text))
        }
    }

    val rendered = blocks
    if (rendered == null) {
        Box(modifier = modifier.background(palette.cardBackground), contentAlignment = Alignment.Center) {
            CircularProgressIndicator(color = palette.accent)
        }
        return
    }

    LazyColumn(
        modifier = modifier.background(palette.cardBackground),
        contentPadding = PaddingValues(horizontal = 18.dp, vertical = 18.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        itemsIndexed(rendered) { _, block ->
            RenderRichMdBlock(
                block = block,
                textColor = textColor,
                inlineCodeBg = inlineCodeBg,
                handleLink = handleLink,
            )
        }
    }
}

private fun splitOversizedMarkdownBlocks(
    blocks: List<RichMdBlock>,
    maxParagraphChars: Int = 700,
    maxCodeLines: Int = 45,
): List<RichMdBlock> {
    val result = ArrayList<RichMdBlock>(blocks.size)
    for (block in blocks) {
        when (block) {
            is RichMdBlock.Paragraph -> {
                if (block.text.length <= maxParagraphChars) {
                    result.add(block)
                } else {
                    for (chunk in splitLongTextForLazyList(block.text, maxChars = maxParagraphChars)) {
                        result.add(RichMdBlock.Paragraph(chunk))
                    }
                }
            }
            is RichMdBlock.Code -> {
                val lines = block.code.split('\n')
                if (lines.size <= maxCodeLines) {
                    result.add(block)
                } else {
                    lines.chunked(maxCodeLines).forEachIndexed { idx, part ->
                        val label = if (idx == 0) block.lang else "${block.lang.ifBlank { "code" }} (cont.)"
                        result.add(RichMdBlock.Code(label, part.joinToString("\n")))
                    }
                }
            }
            else -> result.add(block)
        }
    }
    return result
}

internal fun splitLongTextForLazyList(
    raw: String,
    maxChars: Int = 700,
): List<String> {
    if (raw.length <= maxChars) return listOf(raw)
    val chunks = mutableListOf<String>()
    val buf = StringBuilder()
    fun flush() {
        if (buf.isNotEmpty()) {
            chunks.add(buf.toString())
            buf.clear()
        }
    }
    for (line in raw.split('\n')) {
        if (buf.isNotEmpty() && buf.length + 1 + line.length > maxChars) {
            flush()
        }
        if (line.length <= maxChars) {
            if (buf.isNotEmpty()) buf.append('\n')
            buf.append(line)
        } else {
            flush()
            var start = 0
            while (start < line.length) {
                val end = minOf(line.length, start + maxChars)
                chunks.add(line.substring(start, end))
                start = end
            }
        }
    }
    flush()
    return chunks
}

@Composable
private fun RenderRichMdBlock(
    block: RichMdBlock,
    textColor: Color,
    inlineCodeBg: Color,
    handleLink: (String) -> Unit,
) {
    val palette = LocalMiaoPalette.current
    val context = LocalContext.current
    when (block) {
        is RichMdBlock.Heading -> {
            val size = when (block.level) {
                1 -> 18.sp
                2 -> 16.5.sp
                3 -> 15.5.sp
                else -> 15.sp
            }
            Text(
                text = parseInlineMarkdown(block.text, textColor, size, inlineCodeBg, palette.accent, handleLink),
                color = textColor,
                fontSize = size,
                fontWeight = FontWeight.Bold,
                lineHeight = (size.value + 6f).sp,
            )
        }
        is RichMdBlock.DisplayMath -> {
            DisplayMathBlock(
                latex = block.latex,
                textColor = textColor,
            )
        }
        is RichMdBlock.Table -> {
            MarkdownTableBlock(
                table = block,
                textColor = textColor,
                inlineCodeBg = inlineCodeBg,
                accent = palette.accent,
                onLinkClick = handleLink,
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
                    text = parseInlineMarkdown(block.text, palette.secondaryText, 14.5.sp, inlineCodeBg, palette.accent, handleLink),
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
                    text = parseInlineMarkdown(block.text, textColor, 15.sp, inlineCodeBg, palette.accent, handleLink),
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
                text = parseInlineMarkdown(block.text, textColor, 15.5.sp, inlineCodeBg, palette.accent, handleLink),
                color = textColor,
                fontSize = 15.5.sp,
                lineHeight = 22.5.sp,
            )
        }
    }
}

@Composable
private fun MarkdownTableBlock(
    table: RichMdBlock.Table,
    textColor: Color,
    inlineCodeBg: Color,
    accent: Color,
    onLinkClick: (String) -> Unit,
) {
    val palette = LocalMiaoPalette.current
    val colWidths = remember(table) {
        List(table.headers.size) { col ->
            var maxUnits = estimateVisualUnits(table.headers[col])
            for (row in table.rows) {
                val u = estimateVisualUnits(row.getOrElse(col) { "" })
                if (u > maxUnits) maxUnits = u
            }
            (maxUnits * 8.5f + 24f).coerceIn(68f, 210f).dp
        }
    }
    val totalTableWidth = remember(colWidths) {
        colWidths.fold(0.dp) { acc, w -> acc + w } +
            (0.75.dp * (colWidths.size - 1).coerceAtLeast(0))
    }
    val cellFontSize = 13.5.sp

    Surface(
        shape = RoundedCornerShape(10.dp),
        color = Color.Transparent,
        border = BorderStroke(0.75.dp, palette.hairline),
        modifier = Modifier.fillMaxWidth(),
    ) {
        Box(modifier = Modifier.horizontalScroll(rememberScrollState())) {
            Column(modifier = Modifier.width(totalTableWidth)) {
                // Header row
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .height(IntrinsicSize.Min)
                        .background(palette.subtleFill),
                ) {
                    table.headers.forEachIndexed { col, header ->
                        if (col > 0) {
                            Box(
                                modifier = Modifier
                                    .fillMaxHeight()
                                    .width(0.75.dp)
                                    .background(palette.hairline),
                            )
                        }
                        Box(
                            modifier = Modifier
                                .width(colWidths[col])
                                .padding(horizontal = 10.dp, vertical = 7.dp),
                            contentAlignment = tableAlignToBoxAlignment(table.alignments[col]),
                        ) {
                            Text(
                                text = parseInlineMarkdown(header, textColor, cellFontSize, inlineCodeBg, accent, onLinkClick),
                                color = textColor,
                                fontSize = cellFontSize,
                                fontWeight = FontWeight.SemiBold,
                                lineHeight = 19.sp,
                                textAlign = tableAlignToTextAlign(table.alignments[col]),
                            )
                        }
                    }
                }

                // Body rows
                table.rows.forEach { row ->
                    HorizontalDivider(thickness = 0.75.dp, color = palette.hairline)
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .height(IntrinsicSize.Min),
                    ) {
                        row.forEachIndexed { col, cell ->
                            if (col > 0) {
                                Box(
                                    modifier = Modifier
                                        .fillMaxHeight()
                                        .width(0.75.dp)
                                        .background(palette.hairline),
                                )
                            }
                            Box(
                                modifier = Modifier
                                    .width(colWidths[col])
                                    .padding(horizontal = 10.dp, vertical = 6.dp),
                                contentAlignment = tableAlignToBoxAlignment(table.alignments[col]),
                            ) {
                                Text(
                                    text = parseInlineMarkdown(cell, textColor, cellFontSize, inlineCodeBg, accent, onLinkClick),
                                    color = textColor,
                                    fontSize = cellFontSize,
                                    lineHeight = 19.sp,
                                    textAlign = tableAlignToTextAlign(table.alignments[col]),
                                )
                            }
                        }
                    }
                }
            }
        }
    }
}

private fun estimateVisualUnits(cell: String): Float {
    var units = 0f
    for (c in cell) {
        units += if (c.code > 0x2E7F) 1.75f else 1f
    }
    return units.coerceAtLeast(3f)
}

private fun tableAlignToTextAlign(align: TableAlign): TextAlign = when (align) {
    TableAlign.LEFT -> TextAlign.Start
    TableAlign.CENTER -> TextAlign.Center
    TableAlign.RIGHT -> TextAlign.End
}

private fun tableAlignToBoxAlignment(align: TableAlign): Alignment = when (align) {
    TableAlign.LEFT -> Alignment.CenterStart
    TableAlign.CENTER -> Alignment.Center
    TableAlign.RIGHT -> Alignment.CenterEnd
}

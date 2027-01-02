package dev.miao.app.ui

import android.Manifest
import android.content.Context
import android.content.pm.PackageManager
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.PickVisualMediaRequest
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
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
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.AutoAwesome
import androidx.compose.material.icons.rounded.ChevronRight
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material.icons.rounded.Delete
import androidx.compose.material.icons.rounded.Difference
import androidx.compose.material.icons.rounded.DriveFileRenameOutline
import androidx.compose.material.icons.rounded.EditNote
import androidx.compose.material.icons.rounded.KeyboardArrowDown
import androidx.compose.material.icons.rounded.MoreHoriz
import androidx.compose.material.icons.rounded.PushPin
import androidx.compose.material.icons.rounded.Search
import androidx.compose.material.icons.rounded.Speed
import androidx.compose.material.icons.rounded.Terminal
import androidx.compose.material.icons.rounded.Tune
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import androidx.core.content.ContextCompat
import dev.miao.app.ComposerAttachment
import dev.miao.app.HostClient
import dev.miao.app.OutboxStatus
import dev.miao.app.InteractiveQuestion
import dev.miao.app.R
import dev.miao.app.RemoteDownloadedFile
import dev.miao.app.RemoteSession
import dev.miao.app.extractRemoteFileReferences
import dev.miao.app.extractSentAttachmentRefs
import dev.miao.app.isSentImageFilePath
import dev.miao.app.stripSentAttachmentTags
import dev.miao.core.JsonValue
import dev.miao.core.RenderedSessionMessage
import dev.miao.core.SessionMessageDisplay
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

@Composable
fun SessionScreen(
    remote: RemoteSession,
    onBack: () -> Unit,
    onNewTerminal: (() -> Unit)? = null,
    onClosed: (() -> Unit)? = null,
    applyStatusBarPadding: Boolean = true,
) {
    val palette = LocalMiaoPalette.current
    val scope = rememberCoroutineScope()
    val context = LocalContext.current
    val listState = rememberLazyListState()

    var speech by rememberSaveable(remote.summary.id) { mutableStateOf(false) }
    var speechBackupDraft by remember(remote.summary.id) { mutableStateOf("") }
    var showMenu by remember(remote.summary.id) { mutableStateOf(false) }
    var showRename by rememberSaveable(remote.summary.id) { mutableStateOf(false) }
    var showSettings by rememberSaveable(remote.summary.id) { mutableStateOf(false) }
    var showDiff by rememberSaveable(remote.summary.id) { mutableStateOf(false) }
    var showSearch by rememberSaveable(remote.summary.id) { mutableStateOf(false) }
    var showCloseConfirm by rememberSaveable(remote.summary.id) { mutableStateOf(false) }
    var selectModalText by remember(remote.summary.id) { mutableStateOf<String?>(null) }
    var previewFile by remember(remote.summary.id) { mutableStateOf<RemoteDownloadedFile?>(null) }
    var openingLinkName by remember(remote.summary.id) { mutableStateOf<String?>(null) }
    var linkErrorMessage by remember(remote.summary.id) { mutableStateOf<String?>(null) }
    var attachments by remember { mutableStateOf<List<ComposerAttachment>>(emptyList()) }

    LaunchedEffect(linkErrorMessage) {
        if (linkErrorMessage != null) {
            delay(4_000L)
            linkErrorMessage = null
        }
    }
    var activeQuestion by remember(remote.summary.id) { mutableStateOf<InteractiveQuestion?>(null) }
    var dismissedQuestionIDs by remember(remote.summary.id) { mutableStateOf<Set<String>>(emptySet()) }

    val mediaPicker = rememberLauncherForActivityResult(
        ActivityResultContracts.PickMultipleVisualMedia(4),
    ) { uris ->
        if (uris.isEmpty()) return@rememberLauncherForActivityResult
        scope.launch {
            val loaded = withContext(Dispatchers.IO) {
                uris.mapNotNull { readUriAttachment(context, it) }
            }
            attachments = (attachments + loaded).take(4)
        }
    }

    val filePicker = rememberLauncherForActivityResult(
        ActivityResultContracts.OpenMultipleDocuments(),
    ) { uris ->
        if (uris.isEmpty()) return@rememberLauncherForActivityResult
        scope.launch {
            val loaded = withContext(Dispatchers.IO) {
                uris.mapNotNull { readUriAttachment(context, it) }
            }
            attachments = (attachments + loaded).take(4)
        }
    }

    val micPermission = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { granted ->
        if (granted) {
            speechBackupDraft = remote.draft
            speech = true
        }
    }

    DisposableEffect(remote) {
        remote.appear()
        onDispose {
            remote.userScrolling = false
            remote.disappear()
        }
    }

    val messages = remote.visibleMessages
    val displayedMessages = remember(messages) {
        messages.mapNotNull { SessionMessageDisplay.parse(it) }
    }
    val displayedEntries = remember(displayedMessages) {
        val counts = HashMap<String, Int>(displayedMessages.size)
        displayedMessages.mapIndexed { idx, item ->
            val base = item.id.ifEmpty { "msg-anon-$idx" }
            val seen = counts[base] ?: 0
            counts[base] = seen + 1
            val stableKey = if (seen == 0) base else "$base#$seen"
            stableKey to item
        }
    }
    val execution = remote.pending["execution"]?.takeIf { it["type"]?.string == "running" }
    val running = execution != null
    val pendingQuestions = remote.pendingQuestions()
    val activePendingQuestion = pendingQuestions.firstOrNull()

    val showSyncingTop = remote.loading && displayedMessages.isNotEmpty()
    val showEarlierIndicator = remote.loadingEarlier
    val showEmptyState = displayedMessages.isEmpty() && remote.outbox.isEmpty() && !running && !remote.awaitingReply
    val showTypingDots = (running || remote.awaitingReply) && displayedMessages.lastOrNull()?.isLiveOnly != true && activePendingQuestion == null
    val headerItemsCount = (if (remote.error != null) 1 else 0) +
        (if (showSyncingTop) 1 else 0) +
        (if (showEarlierIndicator) 1 else 0)
    val bottomAnchorIndex = headerItemsCount +
        displayedMessages.size +
        (if (showEmptyState) 1 else 0) +
        remote.outbox.size +
        (if (showTypingDots) 1 else 0) +
        1

    var followsLatest by remember(remote.summary.id) { mutableStateOf(true) }
    var didInitialPin by remember(remote.summary.id) { mutableStateOf(false) }
    var previousHeadKey by remember(remote.summary.id) { mutableStateOf<String?>(null) }
    var previousCount by remember(remote.summary.id) { mutableStateOf(0) }
    var wasLoading by remember(remote.summary.id) { mutableStateOf(remote.loading) }

    // Track explicit user scrolling immediately (even while loadingEarlier is active)
    // using pixel-accurate bottom detection rather than a coarse item-index margin.
    LaunchedEffect(listState, remote.summary.id) {
        snapshotFlow {
            Triple(
                listState.isScrollInProgress,
                listState.isAtBottom(),
                listState.layoutInfo.totalItemsCount,
            )
        }.collect { (scrolling, atBottom, total) ->
            remote.userScrolling = scrolling
            if (scrolling && total > 0) {
                followsLatest = atBottom
            }
        }
    }

    // Clear awaitingReply once a new assistant response arrives, terminal screen updates, or execution settles
    LaunchedEffect(messages.size, remote.historyRevision, running, remote.outbox) {
        if (!remote.awaitingReply) return@LaunchedEffect
        val lastType = messages.lastOrNull()?.let { SessionMessageDisplay.messageType(it) }
        if (messages.size > remote.awaitingBaselineCount || running) {
            if (lastType == "assistant" && !running) {
                remote.awaitingReply = false
            }
        } else if (!running && remote.outbox.none { it.status == OutboxStatus.SENDING || it.status == OutboxStatus.ACCEPTED }) {
            remote.awaitingReply = false
        }
    }

    // Keep latest content pinned only when following bottom and not actively dragging/flinging.
    // Because message items use stable index-independent keys, Compose natively preserves
    // scroll position when earlier turns are prepended above the viewport.
    LaunchedEffect(remote.historyRevision, displayedMessages.size, remote.outbox.size, running, bottomAnchorIndex) {
        val headKey = displayedMessages.firstOrNull()?.let { "${it.id}:${it.type}:${it.text.take(24)}" }
        val countDelta = displayedMessages.size - previousCount
        val prepended = countDelta > 0 && previousHeadKey != null && headKey != previousHeadKey
        previousHeadKey = headKey
        previousCount = displayedMessages.size

        if (listState.isScrollInProgress) return@LaunchedEffect

        if (followsLatest) {
            if (displayedMessages.isNotEmpty() || remote.outbox.isNotEmpty() || showTypingDots) {
                listState.scrollToItem(bottomAnchorIndex)
            }
        } else if (prepended && listState.firstVisibleItemIndex < headerItemsCount) {
            // User was anchored on a header item at the very top; jump to the previous first message.
            listState.scrollToItem(
                index = (headerItemsCount + countDelta).coerceAtLeast(0),
                scrollOffset = 0,
            )
        }
    }

    // Re-pin cleanly once initial sync settles (matching iOS PR #3617) so tall markdown blocks show their bottom.
    LaunchedEffect(remote.loading) {
        if (wasLoading && !remote.loading) {
            val shouldPin = !didInitialPin || followsLatest
            didInitialPin = true
            if (shouldPin && !listState.isScrollInProgress) {
                followsLatest = true
                listState.scrollToItem(bottomAnchorIndex)
                delay(120)
                if (followsLatest && !listState.isScrollInProgress) {
                    listState.scrollToItem(bottomAnchorIndex)
                }
            }
        }
        wasLoading = remote.loading
    }

    // Immediate runtime banner sync when messages or terminal screen update (matching iOS PR #3616)
    LaunchedEffect(messages.size, if (remote.summary.isTerminal) remote.historyRevision else 0, running) {
        delay(350)
        remote.refreshSelection()
    }

    LaunchedEffect(activePendingQuestion?.requestID, dismissedQuestionIDs) {
        val first = activePendingQuestion
        if (first != null && !dismissedQuestionIDs.contains(first.requestID) && activeQuestion?.requestID != first.requestID) {
            activeQuestion = first
        } else if (first == null) {
            activeQuestion = null
            if (dismissedQuestionIDs.isNotEmpty()) dismissedQuestionIDs = emptySet()
        }
    }

    val liveSummary = remote.clientAccess().lists.values.flatten()
        .firstOrNull { it.id == remote.summary.id }
        ?: remote.summary

    Scaffold(
        containerColor = palette.canvas,
        topBar = {
            Column {
                FloatingChatTopBar(
                    title = liveSummary.title,
                    onOpenDrawer = onBack,
                    applyStatusBarPadding = applyStatusBarPadding,
                ) {
                    PricingWindowBadge(compact = true)
                    TopBarPillIcon(
                        icon = Icons.Rounded.Search,
                        contentDescription = "搜索消息",
                        onClick = { showSearch = true },
                    )
                    if (onNewTerminal != null) {
                        TopBarPillIcon(
                            icon = Icons.Rounded.EditNote,
                            contentDescription = "新建终端",
                            onClick = onNewTerminal,
                        )
                    }
                    Box {
                        TopBarPillIcon(
                            icon = Icons.Rounded.MoreHoriz,
                            contentDescription = "更多操作",
                            onClick = { showMenu = true },
                        )
                        DropdownMenu(expanded = showMenu, onDismissRequest = { showMenu = false }) {
                            DropdownMenuItem(
                                text = { Text("配置模型与执行模式") },
                                leadingIcon = { Icon(Icons.Rounded.Tune, contentDescription = null) },
                                onClick = { showMenu = false; showSettings = true },
                            )
                            DropdownMenuItem(
                                text = { Text("查看配额用量 (/usage)") },
                                leadingIcon = { Icon(Icons.Rounded.Speed, contentDescription = null) },
                                onClick = { showMenu = false; remote.runInspection("/usage", "用量与配额") },
                            )
                            if (!remote.summary.isTerminal) {
                                DropdownMenuItem(
                                    text = { Text("查看代码改动 (Diff)") },
                                    leadingIcon = { Icon(Icons.Rounded.Difference, contentDescription = null) },
                                    onClick = { showMenu = false; showDiff = true },
                                )
                            }
                            DropdownMenuItem(
                                text = { Text("重命名会话") },
                                leadingIcon = { Icon(Icons.Rounded.DriveFileRenameOutline, contentDescription = null) },
                                onClick = { showMenu = false; showRename = true },
                            )
                            DropdownMenuItem(
                                text = { Text(if (liveSummary.pinned) "取消置顶" else "置顶会话") },
                                leadingIcon = { Icon(Icons.Rounded.PushPin, contentDescription = null) },
                                onClick = {
                                    showMenu = false
                                    scope.launch {
                                        val ok = remote.pin(!liveSummary.pinned)
                                        if (ok) remote.clientAccess().refreshLists()
                                    }
                                },
                            )
                            HorizontalDivider(color = palette.hairline)
                            DropdownMenuItem(
                                text = {
                                    Text(
                                        if (remote.summary.isTerminal) "关闭电脑端终端页" else "删除会话",
                                        color = MiaoRed,
                                    )
                                },
                                leadingIcon = { Icon(Icons.Rounded.Delete, contentDescription = null, tint = MiaoRed) },
                                onClick = { showMenu = false; showCloseConfirm = true },
                            )
                        }
                    }
                }

                // Slim live runtime status bar right underneath top bar (matching iOS runtimeStatusBar!)
                RuntimeStatusBanner(
                    remote = remote,
                    onClick = { showSettings = true },
                )
            }
        },
        bottomBar = {
            RemoteComposer(
                remote = remote,
                attachments = attachments,
                speechActive = speech,
                pendingQuestion = activePendingQuestion,
                onOpenQuestion = { activeQuestion = it },
                onPickMedia = {
                    mediaPicker.launch(PickVisualMediaRequest(ActivityResultContracts.PickVisualMedia.ImageAndVideo))
                },
                onPickFile = { filePicker.launch(arrayOf("*/*")) },
                onRemoveAttachment = { id -> attachments = attachments.filterNot { it.id == id } },
                onOpenConfig = { showSettings = true },
                onSpeech = {
                    if (speech) {
                        speech = false
                    } else if (ContextCompat.checkSelfPermission(context, Manifest.permission.RECORD_AUDIO) == PackageManager.PERMISSION_GRANTED) {
                        speechBackupDraft = remote.draft
                        speech = true
                    } else {
                        micPermission.launch(Manifest.permission.RECORD_AUDIO)
                    }
                },
                onCancelSpeech = {
                    speech = false
                    remote.edit(speechBackupDraft)
                },
                onSend = { queue, immediate ->
                    val toSend = attachments
                    attachments = emptyList()
                    followsLatest = true
                    scope.launch { remote.send(queue = queue, immediate = immediate, attachments = toSend) }
                },
            )
        },
    ) { padding ->
        Box(Modifier.fillMaxSize().padding(padding)) {
            LazyColumn(
                state = listState,
                modifier = Modifier.fillMaxSize(),
                contentPadding = PaddingValues(horizontal = 14.dp, vertical = 12.dp),
                verticalArrangement = Arrangement.spacedBy(12.dp),
            ) {
            remote.error?.let { err ->
                item("remote-error") {
                    Surface(
                        shape = RoundedCornerShape(12.dp),
                        color = MiaoRed.copy(alpha = 0.12f),
                        modifier = Modifier.fillMaxWidth(),
                    ) {
                        Row(
                            modifier = Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 10.dp),
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(8.dp),
                        ) {
                            Text(err, color = MiaoRed, fontSize = 13.sp, modifier = Modifier.weight(1f))
                            TextButton(onClick = { remote.retrySync() }) {
                                Text("重试", color = MiaoRed, fontWeight = FontWeight.SemiBold, fontSize = 13.sp)
                            }
                        }
                    }
                }
            }

            if (showSyncingTop) {
                item("syncing-latest") {
                    Row(
                        modifier = Modifier.fillMaxWidth().padding(vertical = 4.dp),
                        horizontalArrangement = Arrangement.Center,
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        CircularProgressIndicator(
                            strokeWidth = 2.dp,
                            color = palette.accent,
                            modifier = Modifier.size(14.dp),
                        )
                        Spacer(Modifier.size(8.dp))
                        Text("正在同步最新会话…", fontSize = 12.sp, color = palette.secondaryText)
                    }
                }
            }

            if (showEarlierIndicator) {
                item("loading-earlier") {
                    Row(
                        modifier = Modifier.fillMaxWidth().padding(vertical = 4.dp),
                        horizontalArrangement = Arrangement.Center,
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        CircularProgressIndicator(
                            strokeWidth = 2.dp,
                            color = palette.secondaryText,
                            modifier = Modifier.size(13.dp),
                        )
                        Spacer(Modifier.size(8.dp))
                        Text("正在由近及远加载更早记录…", fontSize = 12.sp, color = palette.secondaryText)
                    }
                }
            } else if (remote.hasEarlierHistory) {
                item("load-earlier-button") {
                    Row(
                        modifier = Modifier.fillMaxWidth().padding(vertical = 4.dp),
                        horizontalArrangement = Arrangement.Center,
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        TextButton(onClick = { remote.loadEarlier() }) {
                            Text("加载更早记录", fontSize = 12.sp, color = palette.accent, fontWeight = FontWeight.Medium)
                        }
                    }
                }
            }

            items(
                items = displayedEntries,
                key = { (stableKey, _) -> stableKey },
            ) { (_, item) ->
                RemoteMessageBubble(
                    item = item,
                    client = remote.clientAccess(),
                    onOpenSelectSheet = { selectModalText = it },
                    onPreviewFile = { previewFile = it },
                    onOpenFileLink = { remotePath ->
                        if (remotePath.isBlank() || openingLinkName != null) return@RemoteMessageBubble
                        val client = remote.clientAccess()
                        val cached = client.cachedDownloadedFile(remotePath)
                        if (cached != null) {
                            previewFile = cached
                        } else {
                            val label = dev.miao.app.pathLastComponent(remotePath).ifBlank { remotePath }
                            openingLinkName = label
                            linkErrorMessage = null
                            scope.launch {
                                try {
                                    previewFile = client.downloadRemoteFileToTemp(remotePath)
                                } catch (err: Throwable) {
                                    linkErrorMessage = "$label：${formatRemoteFilePreviewError(err)}"
                                } finally {
                                    openingLinkName = null
                                }
                            }
                        }
                    },
                )
            }

            if (showEmptyState) {
                item("empty-state") {
                    Column(
                        modifier = Modifier.fillMaxWidth().padding(vertical = 48.dp),
                        horizontalAlignment = Alignment.CenterHorizontally,
                        verticalArrangement = Arrangement.spacedBy(10.dp),
                    ) {
                        if (remote.loading) {
                            CircularProgressIndicator(
                                strokeWidth = 2.5.dp,
                                color = palette.accent,
                                modifier = Modifier.size(22.dp),
                            )
                            Text("正在同步最新会话…", fontSize = 13.5.sp, color = palette.secondaryText)
                        } else {
                            Text(
                                text = if (remote.summary.isTerminal) "当前终端暂无输出，可在下方直接输入指令" else "暂无消息记录",
                                fontSize = 13.5.sp,
                                color = palette.secondaryText,
                            )
                        }
                    }
                }
            }

            items(remote.outbox, key = { it.id }) { item ->
                OutboxCard(
                    item = item,
                    onRetry = { scope.launch { remote.retry(item) } },
                    onDismiss = { remote.dismissOutbox(item.id) },
                )
            }

            if (showTypingDots) {
                item("typing-dots") {
                    TypingDotsBubble(
                        label = if (running) null else "正在等待响应…",
                    )
                }
            }

            item("pending") {
                PendingCard(remote = remote)
            }

            item("bottom-spacer") { Spacer(Modifier.height(8.dp)) }
        }

            if (openingLinkName != null || linkErrorMessage != null) {
                val errText = linkErrorMessage
                Surface(
                    shape = RoundedCornerShape(14.dp),
                    color = palette.cardBackground,
                    border = BorderStroke(0.75.dp, if (errText != null) MiaoRed.copy(alpha = 0.45f) else palette.hairline),
                    shadowElevation = 4.dp,
                    modifier = Modifier
                        .align(Alignment.BottomCenter)
                        .padding(horizontal = 16.dp, vertical = 12.dp),
                ) {
                    Row(
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                        modifier = Modifier.padding(horizontal = 12.dp, vertical = 8.dp),
                    ) {
                        if (errText == null) {
                            CircularProgressIndicator(
                                strokeWidth = 2.dp,
                                color = palette.accent,
                                modifier = Modifier.size(14.dp),
                            )
                            Text(
                                text = "正在加载 $openingLinkName…",
                                fontSize = 12.5.sp,
                                color = palette.primaryText,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                        } else {
                            Text(
                                text = errText,
                                fontSize = 12.5.sp,
                                color = MiaoRed,
                                maxLines = 2,
                                overflow = TextOverflow.Ellipsis,
                            )
                        }
                    }
                }
            }

            if (!followsLatest && displayedMessages.isNotEmpty()) {
                Surface(
                    shape = CircleShape,
                    color = palette.cardBackground,
                    border = BorderStroke(0.75.dp, palette.hairline),
                    shadowElevation = 4.dp,
                    modifier = Modifier
                        .align(Alignment.BottomEnd)
                        .padding(end = 16.dp, bottom = 14.dp)
                        .size(40.dp)
                        .clip(CircleShape)
                        .clickable {
                            followsLatest = true
                            scope.launch { listState.animateScrollToItem(bottomAnchorIndex) }
                        },
                ) {
                    Box(contentAlignment = Alignment.Center) {
                        Icon(
                            imageVector = Icons.Rounded.KeyboardArrowDown,
                            contentDescription = "回到底部",
                            tint = palette.primaryText,
                            modifier = Modifier.size(22.dp),
                        )
                    }
                }
            }
        }
    }

    if (speech) SpeechCapture(remote, onDone = { speech = false })

    selectModalText?.let { txt ->
        SelectableTextModal(text = txt, onDismiss = { selectModalText = null })
    }

    previewFile?.let { file ->
        FilePreviewDialog(file = file, onDismiss = { previewFile = null })
    }

    if (showSearch) {
        MessageSearchModal(
            messages = displayedMessages,
            onJump = { index ->
                showSearch = false
                followsLatest = false
                val targetIndex = headerItemsCount + index
                scope.launch { listState.animateScrollToItem(targetIndex) }
            },
            onDismiss = { showSearch = false },
        )
    }

    activeQuestion?.let { q ->
        InteractiveQuestionDialog(
            question = q,
            onSubmit = { answers ->
                dismissedQuestionIDs = dismissedQuestionIDs + q.requestID
                remote.markQuestionAnswered(q.requestID)
                activeQuestion = null
                scope.launch { remote.replyQuestion(q.requestID, answers, rejected = false) }
            },
            onDismiss = {
                dismissedQuestionIDs = dismissedQuestionIDs + q.requestID
                remote.markQuestionAnswered(q.requestID)
                activeQuestion = null
                scope.launch { remote.replyQuestion(q.requestID, emptyList(), rejected = true) }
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
        var title by rememberSaveable { mutableStateOf(liveSummary.title) }
        AlertDialog(
            onDismissRequest = { showRename = false },
            title = { Text(stringResource(R.string.session_rename_title)) },
            text = { OutlinedTextField(value = title, onValueChange = { title = it }, singleLine = true) },
            confirmButton = {
                BlueDoneButton("保存") {
                    showRename = false
                    scope.launch {
                        val ok = remote.rename(title)
                        if (ok) remote.clientAccess().refreshLists()
                    }
                }
            },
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
                    colors = ButtonDefaults.buttonColors(containerColor = MiaoRed),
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
        Dialog(onDismissRequest = { showDiff = false }, properties = DialogProperties(usePlatformDefaultWidth = false)) {
            Surface(color = palette.canvas, modifier = Modifier.fillMaxSize()) {
                Column(Modifier.fillMaxSize().statusBarsPadding()) {
                    Row(
                        modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 12.dp),
                        horizontalArrangement = Arrangement.SpaceBetween,
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Text("代码改动 (Diff)", fontSize = 17.sp, fontWeight = FontWeight.SemiBold, color = palette.primaryText)
                        IconButton(onClick = { showDiff = false }) {
                            Icon(Icons.Rounded.Close, contentDescription = "关闭", tint = palette.secondaryText)
                        }
                    }
                    HorizontalDivider(color = palette.hairline)
                    when {
                        remote.diffLoading && remote.diff == null -> Box(
                            modifier = Modifier.fillMaxSize(),
                            contentAlignment = Alignment.Center,
                        ) {
                            Column(
                                horizontalAlignment = Alignment.CenterHorizontally,
                                verticalArrangement = Arrangement.spacedBy(10.dp),
                            ) {
                                CircularProgressIndicator(strokeWidth = 2.5.dp, color = palette.accent, modifier = Modifier.size(24.dp))
                                Text(stringResource(R.string.diff_loading), fontSize = 13.5.sp, color = palette.secondaryText)
                            }
                        }
                        remote.diffError != null && remote.diff == null -> Box(
                            modifier = Modifier.fillMaxSize().padding(24.dp),
                            contentAlignment = Alignment.Center,
                        ) {
                            Column(
                                horizontalAlignment = Alignment.CenterHorizontally,
                                verticalArrangement = Arrangement.spacedBy(12.dp),
                            ) {
                                Text(remote.diffError.orEmpty(), color = MiaoRed, fontSize = 14.sp)
                                BlueDoneButton("重试") { scope.launch { remote.loadDiff() } }
                            }
                        }
                        else -> Text(
                            text = remote.diff?.let { renderDiff(context, it) } ?: stringResource(R.string.diff_empty),
                            fontFamily = FontFamily.Monospace,
                            fontSize = 12.sp,
                            lineHeight = 18.sp,
                            color = palette.primaryText,
                            modifier = Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(14.dp),
                        )
                    }
                }
            }
        }
    }
}

@Composable
private fun RuntimeStatusBanner(remote: RemoteSession, onClick: () -> Unit) {
    val palette = LocalMiaoPalette.current
    val sel = remote.selection
    val runtimeID = sel?.effectiveRuntimeID ?: if (remote.summary.isTerminal) "terminal" else "miao"
    val tint = when (runtimeID) {
        "agy" -> MiaoBlue
        "claude" -> MiaoOrange
        "codex" -> MiaoGreen
        "gemini" -> MiaoPurple
        "miao" -> MiaoIndigo
        else -> palette.secondaryText
    }
    val title = sel?.statusTitle ?: if (remote.summary.isTerminal) "当前在 mtty 终端内" else "当前在 miao 中"
    val hint = sel?.statusHint

    Column(modifier = Modifier.fillMaxWidth()) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .background(tint.copy(alpha = 0.07f))
                .clickable(onClick = onClick)
                .padding(horizontal = 14.dp, vertical = 7.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            Icon(
                imageVector = if (runtimeID == "terminal") Icons.Rounded.Terminal else Icons.Rounded.AutoAwesome,
                contentDescription = null,
                tint = tint,
                modifier = Modifier.size(14.dp),
            )
            Text(
                text = title,
                fontSize = 12.5.sp,
                fontWeight = FontWeight.SemiBold,
                color = palette.primaryText,
                maxLines = 1,
            )
            if (!hint.isNullOrBlank()) {
                Text("·", fontSize = 12.5.sp, color = palette.secondaryText)
                Text(
                    text = hint,
                    fontSize = 12.5.sp,
                    color = palette.secondaryText,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.weight(1f),
                )
            } else {
                Spacer(Modifier.weight(1f))
            }
            Icon(
                imageVector = Icons.Rounded.ChevronRight,
                contentDescription = "配置模型",
                tint = palette.secondaryText,
                modifier = Modifier.size(16.dp),
            )
        }
        HorizontalDivider(color = palette.hairline)
    }
}

@Composable
private fun RemoteMessageBubble(
    item: RenderedSessionMessage,
    client: HostClient,
    onOpenSelectSheet: (String) -> Unit,
    onPreviewFile: (RemoteDownloadedFile) -> Unit,
    onOpenFileLink: (String) -> Unit,
) {
    val palette = LocalMiaoPalette.current
    val scope = rememberCoroutineScope()

    if (item.isMetaNotice) {
        Box(
            modifier = Modifier.fillMaxWidth().padding(vertical = 2.dp),
            contentAlignment = Alignment.Center,
        ) {
            Surface(
                shape = RoundedCornerShape(12.dp),
                color = palette.subtleFill,
            ) {
                Text(
                    text = item.text,
                    fontSize = 12.sp,
                    color = palette.secondaryText,
                    modifier = Modifier.padding(horizontal = 10.dp, vertical = 4.dp),
                )
            }
        }
        return
    }

    if (item.isLiveOnly && item.liveActivity != null) {
        TypingDotsBubble(label = item.liveActivity)
        return
    }

    if (item.isUser) {
        val sentRefs = remember(item.text) { extractSentAttachmentRefs(item.text) }
        val cleanedText = remember(item.text) { stripSentAttachmentTags(item.text) }
        val imageRefs = remember(sentRefs) { sentRefs.filter { isSentImageFilePath(it.path) } }
        val otherRefs = remember(sentRefs) { sentRefs.filterNot { isSentImageFilePath(it.path) } }

        Column(
            modifier = Modifier.fillMaxWidth(),
            horizontalAlignment = Alignment.End,
            verticalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            if (imageRefs.isNotEmpty()) {
                RemoteSentImageStrip(
                    references = imageRefs,
                    client = client,
                    onPreview = onPreviewFile,
                )
            }
            if (otherRefs.isNotEmpty()) {
                RemoteFileCardList(
                    references = otherRefs,
                    client = client,
                    onPreview = onPreviewFile,
                )
            }
            if (cleanedText.isNotBlank() || item.attachments.isNotEmpty()) {
                ChatMessageBubble(
                    isUser = true,
                    text = cleanedText,
                    showActions = false,
                    footerTimeMs = item.createdAtMs,
                    onOpenSelectSheet = onOpenSelectSheet,
                    headerContent = if (item.attachments.isNotEmpty()) {
                        {
                            Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                                for (name in item.attachments) {
                                    Surface(
                                        shape = RoundedCornerShape(10.dp),
                                        color = Color.White.copy(alpha = 0.18f),
                                    ) {
                                        Text(
                                            text = "📎 $name",
                                            fontSize = 12.sp,
                                            color = Color.White,
                                            maxLines = 1,
                                            overflow = TextOverflow.Ellipsis,
                                            modifier = Modifier.padding(horizontal = 8.dp, vertical = 4.dp),
                                        )
                                    }
                                }
                            }
                        }
                    } else null,
                )
            }
        }
        return
    }

    val hasHeader = item.attachments.isNotEmpty() ||
        item.reasoning.isNotEmpty() ||
        item.tools.isNotEmpty() ||
        item.errorText != null
    val fileRefs = remember(item.text, item.generatedFiles, item.isRunning, item.type) {
        if (item.type == "assistant" && !item.isRunning) {
            extractRemoteFileReferences(item.text, item.generatedFiles)
        } else {
            emptyList()
        }
    }

    Column(
        modifier = Modifier.fillMaxWidth(),
        horizontalAlignment = Alignment.Start,
        verticalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        ChatMessageBubble(
            isUser = false,
            text = item.text,
            footerMeta = item.modelLabel,
            footerTimeMs = if (item.isTerminalScreen) null else item.createdAtMs,
            showActions = !item.isRunning && item.text.isNotBlank(),
            isTerminalScreen = item.isTerminalScreen,
            onOpenSelectSheet = onOpenSelectSheet,
            onOpenFileLink = onOpenFileLink,
            headerContent = if (hasHeader) {
                {
                    Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                        if (item.attachments.isNotEmpty()) {
                            for (name in item.attachments) {
                                Surface(
                                    shape = RoundedCornerShape(10.dp),
                                    color = palette.subtleFill,
                                ) {
                                    Text(
                                        text = "📎 $name",
                                        fontSize = 12.sp,
                                        color = palette.secondaryText,
                                        maxLines = 1,
                                        overflow = TextOverflow.Ellipsis,
                                        modifier = Modifier.padding(horizontal = 8.dp, vertical = 4.dp),
                                    )
                                }
                            }
                        }
                        for (r in item.reasoning) {
                            CollapsibleThinkingCard(r)
                        }
                        for (tool in item.tools) {
                            CollapsibleToolCard(title = tool.name, detail = tool.detail, status = tool.status)
                        }
                        item.errorText?.let { err ->
                            Text(
                                text = err,
                                color = MiaoRed,
                                fontSize = 13.sp,
                                lineHeight = 18.sp,
                            )
                        }
                    }
                }
            } else null,
            footerInsideContent = if (item.isRunning && !item.liveActivity.isNullOrBlank()) {
                {
                    TypingDotsBubble(label = item.liveActivity)
                }
            } else null,
        )

        if (fileRefs.isNotEmpty()) {
            RemoteFileCardList(
                references = fileRefs,
                client = client,
                onPreview = onPreviewFile,
                modifier = Modifier.padding(start = 4.dp),
            )
        }
    }
}

@Composable
private fun MessageSearchModal(
    messages: List<RenderedSessionMessage>,
    onJump: (Int) -> Unit,
    onDismiss: () -> Unit,
) {
    val palette = LocalMiaoPalette.current
    var query by rememberSaveable { mutableStateOf("") }

    val matches = remember(messages, query) {
        val q = query.trim()
        if (q.isEmpty()) emptyList()
        else messages.mapIndexedNotNull { idx, msg ->
            val text = msg.searchableText
            if (text.contains(q, ignoreCase = true)) {
                Triple(idx, msg.isUser, text)
            } else null
        }
    }

    Dialog(onDismissRequest = onDismiss, properties = DialogProperties(usePlatformDefaultWidth = false)) {
        Surface(color = palette.canvas, modifier = Modifier.fillMaxSize()) {
            Column(Modifier.fillMaxSize().statusBarsPadding()) {
                Row(
                    modifier = Modifier.fillMaxWidth().padding(horizontal = 14.dp, vertical = 10.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    OutlinedTextField(
                        value = query,
                        onValueChange = { query = it },
                        placeholder = { Text("搜索当前会话消息…") },
                        singleLine = true,
                        shape = RoundedCornerShape(14.dp),
                        modifier = Modifier.weight(1f),
                    )
                    TextButton(onClick = onDismiss) { Text("取消", color = palette.accent) }
                }
                HorizontalDivider(color = palette.hairline)
                if (query.isBlank()) {
                    Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
                        Text("输入关键词搜索本会话内容", color = palette.secondaryText, fontSize = 14.sp)
                    }
                } else if (matches.isEmpty()) {
                    Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
                        Text("未找到匹配的消息", color = palette.secondaryText, fontSize = 14.sp)
                    }
                } else {
                    LazyColumn(
                        contentPadding = PaddingValues(14.dp),
                        verticalArrangement = Arrangement.spacedBy(10.dp),
                    ) {
                        items(matches) { (index, isUser, text) ->
                            Surface(
                                shape = RoundedCornerShape(14.dp),
                                color = palette.subtleFill,
                                modifier = Modifier.fillMaxWidth().clip(RoundedCornerShape(14.dp)).clickable { onJump(index) },
                            ) {
                                Column(Modifier.padding(12.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                                    Text(
                                        if (isUser) "我" else "助手",
                                        fontSize = 11.5.sp,
                                        fontWeight = FontWeight.SemiBold,
                                        color = if (isUser) palette.accent else palette.secondaryText,
                                    )
                                    Text(
                                        text,
                                        fontSize = 14.sp,
                                        color = palette.primaryText,
                                        maxLines = 3,
                                        overflow = TextOverflow.Ellipsis,
                                    )
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

private fun renderDiff(context: Context, value: JsonValue): String {
    val files = value["diff"]?.array ?: value["files"]?.array ?: value.array ?: emptyList()
    if (files.isEmpty()) return context.getString(R.string.diff_empty)
    return files.joinToString("\n\n") { file ->
        val path = file["file"]?.string ?: file["path"]?.string ?: "(unknown)"
        val additions = file["additions"]?.long ?: 0L
        val deletions = file["deletions"]?.long ?: 0L
        val patch = file["patch"]?.string ?: file["after"]?.string?.take(400) ?: ""
        "=== $path (+$additions / -$deletions) ===\n$patch"
    }
}

private fun LazyListState.isAtBottom(tolerancePx: Int = 96): Boolean {
    if (!canScrollForward) return true
    val info = layoutInfo
    val last = info.visibleItemsInfo.lastOrNull() ?: return true
    val total = info.totalItemsCount
    if (total <= 0 || last.index < total - 2) return false
    return (last.offset + last.size) <= info.viewportEndOffset + tolerancePx
}

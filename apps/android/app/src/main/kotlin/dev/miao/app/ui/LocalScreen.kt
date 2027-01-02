package dev.miao.app.ui

import android.Manifest
import android.content.Intent
import android.content.pm.PackageManager
import android.graphics.BitmapFactory
import android.net.Uri
import android.util.LruCache
import java.io.File
import android.os.Bundle
import android.os.SystemClock
import android.speech.RecognitionListener
import android.speech.RecognizerIntent
import android.speech.SpeechRecognizer
import android.widget.Toast
import androidx.activity.compose.BackHandler
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.PickVisualMediaRequest
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.AccountBalanceWallet
import androidx.compose.material.icons.rounded.Add
import androidx.compose.material.icons.rounded.ArrowUpward
import androidx.compose.material.icons.rounded.AttachFile
import androidx.compose.material.icons.rounded.Check
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material.icons.rounded.ContentCopy
import androidx.compose.material.icons.rounded.Delete
import androidx.compose.material.icons.rounded.DriveFileRenameOutline
import androidx.compose.material.icons.rounded.Edit
import androidx.compose.material.icons.rounded.EditNote
import androidx.compose.material.icons.rounded.Folder
import androidx.compose.material.icons.rounded.GraphicEq
import androidx.compose.material.icons.rounded.Image
import androidx.compose.material.icons.rounded.Key
import androidx.compose.material.icons.rounded.KeyboardArrowDown
import androidx.compose.material.icons.rounded.Login
import androidx.compose.material.icons.rounded.Memory
import androidx.compose.material.icons.rounded.Mic
import androidx.compose.material.icons.rounded.MoreHoriz
import androidx.compose.material.icons.rounded.OpenInNew
import androidx.compose.material.icons.rounded.Palette
import androidx.compose.material.icons.rounded.Refresh
import androidx.compose.material.icons.rounded.Settings
import androidx.compose.material.icons.rounded.Stop
import androidx.compose.material.icons.rounded.Tune
import androidx.compose.material.icons.rounded.Videocam
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.core.content.ContextCompat
import dev.miao.app.RemoteDownloadedFile
import dev.miao.app.formatFileSize
import dev.miao.app.local.LocalAgent
import dev.miao.app.local.LocalDraftAttachment
import dev.miao.app.local.LocalImageRenderer
import dev.miao.app.local.LocalImages
import dev.miao.app.local.LocalMessage
import dev.miao.app.local.LocalPreset
import dev.miao.app.local.LocalPresets
import dev.miao.app.local.LocalProvider
import dev.miao.app.decodeStandardBase64OrNull
import dev.miao.core.DictationText
import dev.miao.core.MiaoWalletSnapshot
import dev.miao.core.ProviderBalance
import dev.miao.core.ProviderBalanceKind
import dev.miao.core.ProviderBalanceSnapshot
import java.util.Locale
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

private const val LOCAL_WINDOW_CHAR_BUDGET = 32_000
private const val LOCAL_WINDOW_MIN_MESSAGES = 10
private const val STOP_COOLDOWN_MS = 450L

@Composable
fun LocalScreen(
    agent: LocalAgent,
    walletSnapshot: MiaoWalletSnapshot? = null,
    walletBusy: Boolean = false,
    walletError: String? = null,
    onRefreshWallet: () -> Unit = {},
    onOpenDrawer: () -> Unit,
    onOpenSettings: () -> Unit,
    onOpenAppearance: () -> Unit,
    onOpenConfigExternal: Boolean = false,
    onConfigClosed: () -> Unit = {},
    applyStatusBarPadding: Boolean = true,
) {
    val palette = LocalMiaoPalette.current
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val listState = rememberLazyListState()
    val composerFocus = remember { FocusRequester() }

    var draft by rememberSaveable { mutableStateOf("") }
    var attachments by remember { mutableStateOf<List<LocalDraftAttachment>>(emptyList()) }
    var loadingAttachments by remember { mutableStateOf(false) }
    var showMenu by remember { mutableStateOf(false) }
    var showConfig by rememberSaveable { mutableStateOf(false) }
    var showBalance by rememberSaveable { mutableStateOf(false) }
    var showRename by rememberSaveable { mutableStateOf(false) }
    var showMoveGroup by rememberSaveable { mutableStateOf(false) }
    var selectModalText by remember { mutableStateOf<String?>(null) }
    var previewFile by remember(agent.currentID) { mutableStateOf<RemoteDownloadedFile?>(null) }
    var speechActive by rememberSaveable { mutableStateOf(false) }
    var speechBackup by remember { mutableStateOf("") }
    var lastStopTapMs by remember { mutableLongStateOf(0L) }
    var showAllHistory by remember(agent.currentID) { mutableStateOf(false) }
    var followsLatest by remember(agent.currentID) { mutableStateOf(true) }
    var lastAutoScrollMs by remember { mutableLongStateOf(0L) }
    var wasBusy by remember { mutableStateOf(false) }

    val activeProvider = agent.provider
    val activeKind = remember(activeProvider.id, activeProvider.authKind, activeProvider.baseURL) {
        agent.balanceKind(activeProvider)
    }
    val activeBalanceBadge: String? = when {
        !agent.ready -> walletSnapshot?.formattedHeadlineAmount
        activeKind == ProviderBalanceKind.MiaoWallet -> walletSnapshot?.formattedHeadlineAmount
        else -> agent.providerBalances[activeProvider.id]?.compactBadge
    }

    LaunchedEffect(onOpenConfigExternal) {
        if (onOpenConfigExternal) showConfig = true
    }

    LaunchedEffect(agent.selectedID, agent.ready) {
        if (!agent.ready) return@LaunchedEffect
        val current = agent.provider
        val kind = agent.balanceKind(current)
        if (kind == ProviderBalanceKind.MiaoWallet) {
            if (walletSnapshot == null) onRefreshWallet()
        } else if (ProviderBalance.supportsLiveQuery(kind)) {
            agent.refreshProviderBalance(current.id, force = false)
        }
    }

    LaunchedEffect(agent.busy) {
        if (wasBusy && !agent.busy && agent.ready) {
            val current = agent.provider
            val kind = agent.balanceKind(current)
            if (kind == ProviderBalanceKind.MiaoWallet) {
                onRefreshWallet()
            } else if (ProviderBalance.supportsLiveQuery(kind)) {
                agent.refreshProviderBalance(current.id, force = true)
            }
        }
        wasBusy = agent.busy
    }

    // Reset transient speech/loading state when switching sessions.
    LaunchedEffect(agent.currentID) {
        speechActive = false
        followsLatest = true
    }

    val mediaPicker = rememberLauncherForActivityResult(
        ActivityResultContracts.PickMultipleVisualMedia(LocalImages.MAX_ATTACHMENTS),
    ) { uris ->
        if (uris.isEmpty()) return@rememberLauncherForActivityResult
        scope.launch {
            loadingAttachments = true
            try {
                val remaining = (LocalImages.MAX_ATTACHMENTS - attachments.size).coerceAtLeast(0)
                val targetUris = uris.take(remaining)
                val compact = (attachments.size + targetUris.size) > 6
                val prepared = withContext(Dispatchers.IO) {
                    targetUris.mapNotNull { uri ->
                        LocalImages.prepareAttachment(context, uri, agent.workspace, compactImage = compact)
                    }
                }
                attachments = (attachments + prepared).take(LocalImages.MAX_ATTACHMENTS)
            } finally {
                loadingAttachments = false
            }
        }
    }

    val filePicker = rememberLauncherForActivityResult(
        ActivityResultContracts.OpenMultipleDocuments(),
    ) { uris ->
        if (uris.isEmpty()) return@rememberLauncherForActivityResult
        scope.launch {
            loadingAttachments = true
            try {
                val remaining = (LocalImages.MAX_ATTACHMENTS - attachments.size).coerceAtLeast(0)
                val targetUris = uris.take(remaining)
                val compact = (attachments.size + targetUris.size) > 6
                val prepared = withContext(Dispatchers.IO) {
                    targetUris.mapNotNull { uri ->
                        LocalImages.prepareAttachment(context, uri, agent.workspace, compactImage = compact)
                    }
                }
                attachments = (attachments + prepared).take(LocalImages.MAX_ATTACHMENTS)
            } finally {
                loadingAttachments = false
            }
        }
    }

    val micPermission = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { granted ->
        if (granted) {
            speechBackup = draft
            speechActive = true
        }
    }

    val currentSession = agent.sessions.firstOrNull { it.id == agent.currentID }
    val title = currentSession?.title?.ifBlank { "新对话" } ?: "新对话"
    val allMessages = agent.messages
    val liveStreaming = agent.streamingText
    val hasLiveRow = liveStreaming.isNotEmpty()

    // Character-budgeted message window for very long histories (matching iOS #3669).
    val (visibleMessages, hiddenCount) = remember(allMessages, showAllHistory) {
        if (showAllHistory || allMessages.size <= LOCAL_WINDOW_MIN_MESSAGES) {
            allMessages to 0
        } else {
            var chars = 0
            var start = allMessages.size
            while (start > 0) {
                val nextChars = chars + allMessages[start - 1].text.length
                val count = allMessages.size - (start - 1)
                if (count > LOCAL_WINDOW_MIN_MESSAGES && nextChars > LOCAL_WINDOW_CHAR_BUDGET) break
                chars = nextChars
                start -= 1
            }
            allMessages.subList(start, allMessages.size) to start
        }
    }

    // Track whether the user manually scrolled up away from the bottom.
    LaunchedEffect(listState) {
        snapshotFlow {
            val info = listState.layoutInfo
            val total = info.totalItemsCount
            val lastVisible = info.visibleItemsInfo.lastOrNull()
            val atBottom = lastVisible == null ||
                (lastVisible.index >= total - 2 && lastVisible.offset + lastVisible.size <= info.viewportEndOffset + 96)
            listState.isScrollInProgress to atBottom
        }.collect { (scrolling, atBottom) ->
            if (scrolling && !atBottom) {
                followsLatest = false
            } else if (atBottom) {
                followsLatest = true
            }
        }
    }

    // Pin smoothly without animation jitter when new messages arrive or streaming grows.
    LaunchedEffect(allMessages.size, hasLiveRow) {
        if (followsLatest && (allMessages.isNotEmpty() || hasLiveRow)) {
            val lastIdx = (listState.layoutInfo.totalItemsCount - 1).coerceAtLeast(0)
            listState.scrollToItem(lastIdx, Int.MAX_VALUE / 2)
        }
    }

    LaunchedEffect(liveStreaming.length) {
        if (!followsLatest || liveStreaming.isEmpty()) return@LaunchedEffect
        val now = SystemClock.uptimeMillis()
        if (now - lastAutoScrollMs < 120L) return@LaunchedEffect
        lastAutoScrollMs = now
        val lastIdx = (listState.layoutInfo.totalItemsCount - 1).coerceAtLeast(0)
        listState.scrollToItem(lastIdx, Int.MAX_VALUE / 2)
    }

    Scaffold(
        containerColor = palette.canvas,
        topBar = {
            FloatingChatTopBar(
                title = title,
                onOpenDrawer = onOpenDrawer,
                applyStatusBarPadding = applyStatusBarPadding,
            ) {
                if (!agent.ready || activeKind == ProviderBalanceKind.MiaoWallet) {
                    PricingWindowBadge(compact = true)
                }
                if (activeBalanceBadge != null) {
                    Surface(
                        shape = RoundedCornerShape(999.dp),
                        color = palette.accent.copy(alpha = 0.14f),
                        modifier = Modifier
                            .padding(horizontal = 2.dp)
                            .clip(RoundedCornerShape(999.dp))
                            .clickable { showBalance = true },
                    ) {
                        Row(
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(3.dp),
                            modifier = Modifier.padding(horizontal = 7.dp, vertical = 3.dp),
                        ) {
                            Icon(
                                imageVector = Icons.Rounded.AccountBalanceWallet,
                                contentDescription = "查看余额与配额",
                                tint = palette.accent,
                                modifier = Modifier.size(12.dp),
                            )
                            Text(
                                text = activeBalanceBadge,
                                color = palette.accent,
                                fontSize = 11.sp,
                                fontWeight = FontWeight.SemiBold,
                                maxLines = 1,
                                softWrap = false,
                            )
                        }
                    }
                } else {
                    TopBarPillIcon(
                        icon = Icons.Rounded.AccountBalanceWallet,
                        contentDescription = "查看余额与配额",
                        onClick = { showBalance = true },
                    )
                }
                TopBarPillIcon(
                    icon = Icons.Rounded.EditNote,
                    contentDescription = "新对话",
                    onClick = { agent.newSession() },
                )
                Box {
                    TopBarPillIcon(
                        icon = Icons.Rounded.MoreHoriz,
                        contentDescription = "更多",
                        onClick = { showMenu = true },
                    )
                    DropdownMenu(expanded = showMenu, onDismissRequest = { showMenu = false }) {
                        DropdownMenuItem(
                            text = {
                                val label = agent.displayName(agent.provider.model).ifBlank { agent.provider.model }
                                Text(if (label.isBlank()) "配置模型" else "模型：$label")
                            },
                            leadingIcon = { Icon(Icons.Rounded.Tune, contentDescription = null) },
                            onClick = { showMenu = false; showConfig = true },
                        )
                        DropdownMenuItem(
                            text = {
                                Text(
                                    if (activeBalanceBadge != null) "余额与配额（$activeBalanceBadge）"
                                    else "余额与配额",
                                )
                            },
                            leadingIcon = { Icon(Icons.Rounded.AccountBalanceWallet, contentDescription = null) },
                            onClick = { showMenu = false; showBalance = true },
                        )
                        if (currentSession != null) {
                            DropdownMenuItem(
                                text = { Text("重命名会话") },
                                leadingIcon = { Icon(Icons.Rounded.DriveFileRenameOutline, contentDescription = null) },
                                onClick = { showMenu = false; showRename = true },
                            )
                            DropdownMenuItem(
                                text = { Text("移动到分组") },
                                leadingIcon = { Icon(Icons.Rounded.Folder, contentDescription = null) },
                                onClick = { showMenu = false; showMoveGroup = true },
                            )
                        }
                        HorizontalDivider(color = palette.hairline)
                        DropdownMenuItem(
                            text = { Text("外观") },
                            leadingIcon = { Icon(Icons.Rounded.Palette, contentDescription = null) },
                            onClick = { showMenu = false; onOpenAppearance() },
                        )
                        DropdownMenuItem(
                            text = { Text("设置") },
                            leadingIcon = { Icon(Icons.Rounded.Settings, contentDescription = null) },
                            onClick = { showMenu = false; onOpenSettings() },
                        )
                        if (allMessages.isNotEmpty()) {
                            HorizontalDivider(color = palette.hairline)
                            DropdownMenuItem(
                                text = { Text("清空当前对话", color = MiaoRed) },
                                leadingIcon = { Icon(Icons.Rounded.Delete, contentDescription = null, tint = MiaoRed) },
                                onClick = { showMenu = false; agent.clear() },
                            )
                        }
                    }
                }
            }
        },
        bottomBar = {
            LocalFloatingComposer(
                agent = agent,
                draft = draft,
                attachments = attachments,
                loadingAttachments = loadingAttachments,
                speechActive = speechActive,
                focusRequester = composerFocus,
                onDraftChange = { draft = it },
                onRemoveAttachment = { id -> attachments = attachments.filterNot { it.id == id } },
                onPickMedia = {
                    mediaPicker.launch(PickVisualMediaRequest(ActivityResultContracts.PickVisualMedia.ImageAndVideo))
                },
                onPickFiles = {
                    filePicker.launch(arrayOf("*/*"))
                },
                onOpenConfig = { showConfig = true },
                onStop = {
                    lastStopTapMs = SystemClock.uptimeMillis()
                    agent.stop()
                },
                onSpeech = {
                    if (!speechActive && SystemClock.uptimeMillis() - lastStopTapMs < STOP_COOLDOWN_MS) {
                        return@LocalFloatingComposer
                    }
                    if (speechActive) {
                        speechActive = false
                    } else if (ContextCompat.checkSelfPermission(context, Manifest.permission.RECORD_AUDIO) == PackageManager.PERMISSION_GRANTED) {
                        speechBackup = draft
                        speechActive = true
                    } else {
                        micPermission.launch(Manifest.permission.RECORD_AUDIO)
                    }
                },
                onCancelSpeech = {
                    speechActive = false
                    draft = speechBackup
                },
                onSend = {
                    val text = draft.trim()
                    if (text.isEmpty() && attachments.isEmpty()) return@LocalFloatingComposer
                    val toSendAttachments = attachments
                    draft = ""
                    attachments = emptyList()
                    followsLatest = true
                    agent.send(text = text, attachments = toSendAttachments)
                },
            )
        },
    ) { padding ->
        Column(Modifier.fillMaxSize().padding(padding)) {
            if (!agent.ready && allMessages.isEmpty() && !hasLiveRow) {
                Box(Modifier.weight(1f).fillMaxWidth(), contentAlignment = Alignment.Center) {
                    Column(
                        modifier = Modifier.padding(horizontal = 32.dp),
                        horizontalAlignment = Alignment.CenterHorizontally,
                        verticalArrangement = Arrangement.spacedBy(14.dp),
                    ) {
                        MiaoCatMark(size = 64.dp)
                        Text(
                            "欢迎使用 miao",
                            fontSize = 22.sp,
                            fontWeight = FontWeight.Bold,
                            color = palette.primaryText,
                        )
                        Text(
                            "配置本地模型即可直接对话，或从左侧栏开启「远程控制」连接电脑上的 mtty 与 agy。",
                            fontSize = 14.sp,
                            lineHeight = 21.sp,
                            color = palette.secondaryText,
                            textAlign = TextAlign.Center,
                        )
                        Spacer(Modifier.height(4.dp))
                        BlueDoneButton("配置本机模型", modifier = Modifier.fillMaxWidth(0.75f).height(46.dp)) {
                            showConfig = true
                        }
                        OutlinedButton(
                            onClick = onOpenDrawer,
                            shape = RoundedCornerShape(14.dp),
                            modifier = Modifier.fillMaxWidth(0.75f).height(46.dp),
                        ) {
                            Text("打开侧栏 / 远程控制", color = palette.primaryText)
                        }
                    }
                }
            } else if (allMessages.isEmpty() && !hasLiveRow) {
                Box(Modifier.weight(1f).fillMaxWidth(), contentAlignment = Alignment.Center) {
                    Column(
                        horizontalAlignment = Alignment.CenterHorizontally,
                        verticalArrangement = Arrangement.spacedBy(10.dp),
                        modifier = Modifier.padding(32.dp),
                    ) {
                        MiaoCatMark(size = 54.dp)
                        Text("有什么可以帮你？", fontSize = 19.sp, fontWeight = FontWeight.SemiBold, color = palette.primaryText)
                        Text(
                            "当前模型：${agent.composerModelLabel}",
                            fontSize = 13.sp,
                            color = palette.secondaryText,
                        )
                    }
                }
            } else {
                Box(Modifier.weight(1f).fillMaxWidth()) {
                LazyColumn(
                    state = listState,
                    modifier = Modifier.fillMaxSize(),
                    contentPadding = PaddingValues(horizontal = 14.dp, vertical = 12.dp),
                    verticalArrangement = Arrangement.spacedBy(12.dp),
                ) {
                    if (hiddenCount > 0) {
                        item("local-expand-history") {
                            Box(Modifier.fillMaxWidth(), contentAlignment = Alignment.Center) {
                                Surface(
                                    shape = CircleShape,
                                    color = palette.subtleFill,
                                    modifier = Modifier.clip(CircleShape).clickable { showAllHistory = true },
                                ) {
                                    Text(
                                        text = "展开更早消息（还有 $hiddenCount 条）",
                                        fontSize = 12.5.sp,
                                        color = palette.secondaryText,
                                        modifier = Modifier.padding(horizontal = 14.dp, vertical = 6.dp),
                                    )
                                }
                            }
                        }
                    }

                    items(visibleMessages, key = { it.id }) { msg ->
                        LocalMessageRow(
                            msg = msg,
                            agent = agent,
                            onOpenSelectSheet = { selectModalText = it },
                            onPreviewFile = { previewFile = it },
                            onEditAndResend = { targetMsg ->
                                val rewound = agent.rewind(targetMsg.id)
                                if (rewound != null) {
                                    draft = rewound.text
                                    attachments = rewound.attachments
                                    runCatching { composerFocus.requestFocus() }
                                }
                            },
                        )
                    }

                    if (hasLiveRow) {
                        item("local-live-streaming") {
                            Column(
                                modifier = Modifier.fillMaxWidth().padding(horizontal = 4.dp, vertical = 2.dp),
                                verticalArrangement = Arrangement.spacedBy(6.dp),
                            ) {
                                StreamingMarkdownView(
                                    text = liveStreaming,
                                    textColor = palette.primaryText,
                                    modifier = Modifier.fillMaxWidth(),
                                )
                            }
                        }
                    }

                    agent.transientStatus?.let { status ->
                        item("local-transient-status") {
                            Surface(
                                shape = RoundedCornerShape(12.dp),
                                color = palette.subtleFill,
                                modifier = Modifier.fillMaxWidth(),
                            ) {
                                Row(
                                    modifier = Modifier.padding(horizontal = 12.dp, vertical = 8.dp),
                                    verticalAlignment = Alignment.CenterVertically,
                                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                                ) {
                                    CircularProgressIndicator(
                                        strokeWidth = 2.dp,
                                        color = palette.accent,
                                        modifier = Modifier.size(13.dp),
                                    )
                                    Text(status, color = palette.secondaryText, fontSize = 12.5.sp)
                                }
                            }
                        }
                    }

                    agent.error?.let { err ->
                        item("local-err") {
                            Surface(
                                shape = RoundedCornerShape(14.dp),
                                color = MiaoRed.copy(alpha = 0.11f),
                                border = BorderStroke(0.75.dp, MiaoRed.copy(alpha = 0.25f)),
                                modifier = Modifier.fillMaxWidth(),
                            ) {
                                Column(
                                    modifier = Modifier.padding(12.dp),
                                    verticalArrangement = Arrangement.spacedBy(8.dp),
                                ) {
                                    Text(err, color = MiaoRed, fontSize = 13.sp, lineHeight = 18.sp)
                                    if (!agent.busy && agent.ready) {
                                        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                                            if (agent.canContinueLast) {
                                                Surface(
                                                    shape = RoundedCornerShape(10.dp),
                                                    color = palette.accent,
                                                    modifier = Modifier.clip(RoundedCornerShape(10.dp)).clickable {
                                                        followsLatest = true
                                                        agent.continueLast()
                                                    },
                                                ) {
                                                    Text(
                                                        "继续生成",
                                                        color = Color.White,
                                                        fontSize = 12.5.sp,
                                                        fontWeight = FontWeight.SemiBold,
                                                        modifier = Modifier.padding(horizontal = 12.dp, vertical = 6.dp),
                                                    )
                                                }
                                            }
                                            Surface(
                                                shape = RoundedCornerShape(10.dp),
                                                color = palette.cardBackground,
                                                border = BorderStroke(0.75.dp, palette.hairline),
                                                modifier = Modifier.clip(RoundedCornerShape(10.dp)).clickable {
                                                    followsLatest = true
                                                    agent.retryLast()
                                                },
                                            ) {
                                                Text(
                                                    "重新生成",
                                                    color = palette.primaryText,
                                                    fontSize = 12.5.sp,
                                                    fontWeight = FontWeight.Medium,
                                                    modifier = Modifier.padding(horizontal = 12.dp, vertical = 6.dp),
                                                )
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }

                    if (agent.busy && !hasLiveRow) {
                        item("local-typing") { TypingDotsBubble(label = agent.transientStatus ?: "正在等待回复…") }
                    }
                    item("local-spacer") { Spacer(Modifier.height(8.dp)) }
                }

                if (!followsLatest && (visibleMessages.isNotEmpty() || hasLiveRow)) {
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
                                scope.launch {
                                    val lastIdx = (listState.layoutInfo.totalItemsCount - 1).coerceAtLeast(0)
                                    listState.animateScrollToItem(lastIdx)
                                }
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

            agent.approval?.let { approval ->
                Surface(
                    shape = RoundedCornerShape(16.dp),
                    color = MiaoOrange.copy(alpha = 0.12f),
                    border = BorderStroke(0.75.dp, MiaoOrange.copy(alpha = 0.30f)),
                    modifier = Modifier.fillMaxWidth().padding(horizontal = 14.dp, vertical = 6.dp),
                ) {
                    Column(Modifier.padding(12.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                        Text("工具审批 · ${approval.tool}", fontWeight = FontWeight.SemiBold, fontSize = 14.sp, color = palette.primaryText)
                        Text(approval.detail, fontSize = 13.sp, color = palette.secondaryText)
                        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                            BlueDoneButton("允许", modifier = Modifier.weight(1f)) { agent.resolve(true) }
                            OutlinedButton(onClick = { agent.resolve(false) }, modifier = Modifier.weight(1f)) {
                                Text("拒绝", color = MiaoRed)
                            }
                        }
                    }
                }
            }
        }
    }

    if (speechActive) {
        LocalSpeechCapture(
            currentDraft = draft,
            onUpdateDraft = { draft = it },
            onDone = { speechActive = false },
        )
    }

    selectModalText?.let { txt ->
        SelectableTextModal(text = txt, onDismiss = { selectModalText = null })
    }

    previewFile?.let { file ->
        FilePreviewDialog(file = file, onDismiss = { previewFile = null })
    }

    agent.pendingQuestion?.let { q ->
        InteractiveQuestionDialog(
            question = q,
            onSubmit = { answers -> agent.resolveQuestion(answers, rejected = false) },
            onDismiss = { agent.resolveQuestion(emptyList(), rejected = true) },
        )
    }

    if (showConfig) {
        LocalConfigSheet(
            agent = agent,
            onOpenBalance = {
                showConfig = false
                onConfigClosed()
                showBalance = true
            },
            onDismiss = {
                showConfig = false
                onConfigClosed()
            },
        )
    }

    if (showBalance) {
        ProviderBalanceSheet(
            agent = agent,
            walletSnapshot = walletSnapshot,
            walletBusy = walletBusy,
            walletError = walletError,
            onRefreshWallet = onRefreshWallet,
            onOpenProviders = {
                showBalance = false
                showConfig = true
            },
            onDismiss = { showBalance = false },
        )
    }

    if (showRename && currentSession != null) {
        var name by rememberSaveable { mutableStateOf(currentSession.title) }
        AlertDialog(
            onDismissRequest = { showRename = false },
            title = { Text("重命名会话") },
            text = { OutlinedTextField(value = name, onValueChange = { name = it }, singleLine = true) },
            confirmButton = {
                BlueDoneButton("保存") {
                    agent.renameSession(currentSession.id, name)
                    showRename = false
                }
            },
            dismissButton = { TextButton(onClick = { showRename = false }) { Text("取消") } },
        )
    }

    if (showMoveGroup && currentSession != null) {
        AlertDialog(
            onDismissRequest = { showMoveGroup = false },
            title = { Text("移动到分组") },
            text = {
                Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                    for (group in agent.groups) {
                        Surface(
                            shape = RoundedCornerShape(10.dp),
                            color = if (currentSession.groupID == group.id) palette.accent.copy(alpha = 0.12f) else palette.subtleFill,
                            modifier = Modifier.fillMaxWidth().clip(RoundedCornerShape(10.dp)).clickable {
                                agent.moveSession(currentSession.id, group.id)
                                showMoveGroup = false
                            },
                        ) {
                            Row(Modifier.padding(12.dp), horizontalArrangement = Arrangement.SpaceBetween) {
                                Text(group.name, color = palette.primaryText)
                                if (currentSession.groupID == group.id) {
                                    Icon(Icons.Rounded.Check, contentDescription = null, tint = palette.accent, modifier = Modifier.size(18.dp))
                                }
                            }
                        }
                    }
                    if (currentSession.groupID != null) {
                        TextButton(onClick = {
                            agent.moveSession(currentSession.id, null)
                            showMoveGroup = false
                        }) { Text("移出当前分组") }
                    }
                    if (agent.groups.isEmpty()) {
                        Text("暂无自定义分组，可在左侧栏右上角新建分组。", fontSize = 13.sp, color = palette.secondaryText)
                    }
                }
            },
            confirmButton = { TextButton(onClick = { showMoveGroup = false }) { Text("关闭") } },
        )
    }
}

@OptIn(ExperimentalFoundationApi::class)
@Composable
private fun LocalMessageRow(
    msg: LocalMessage,
    agent: LocalAgent,
    onOpenSelectSheet: (String) -> Unit,
    onPreviewFile: (RemoteDownloadedFile) -> Unit,
    onEditAndResend: (LocalMessage) -> Unit,
) {
    val context = LocalContext.current
    when (msg.role) {
        LocalMessage.Role.User -> {
            var showUserMenu by remember { mutableStateOf(false) }
            val scope = rememberCoroutineScope()
            val decodedBitmaps = rememberLocalDecodedImages(msg.id, msg.images)
            val userFiles = remember(msg.id, msg.files, agent.fileSyncRevision) { agent.attachedUserFiles(msg) }
            Column(
                modifier = Modifier.fillMaxWidth(),
                horizontalAlignment = Alignment.End,
                verticalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                if (decodedBitmaps.isNotEmpty()) {
                    LocalInlineImageStrip(
                        bitmaps = decodedBitmaps,
                        alignment = Alignment.End,
                        onTapIndex = { idx ->
                            val b64 = msg.images.getOrNull(idx) ?: return@LocalInlineImageStrip
                            scope.launch {
                                val file = materializeInlinePreviewFile(context, "${msg.id}_$idx", b64)
                                if (file != null) onPreviewFile(file)
                            }
                        },
                    )
                }
                if (userFiles.isNotEmpty()) {
                    Column(
                        horizontalAlignment = Alignment.End,
                        verticalArrangement = Arrangement.spacedBy(6.dp),
                    ) {
                        for (file in userFiles) {
                            val (icon, tint) = fileCardIconStyle(file.extension)
                            FileActionCard(
                                name = file.name,
                                extension = file.extension,
                                sizeText = formatFileSize(file.size),
                                icon = icon,
                                tint = tint,
                                onClick = { onPreviewFile(file) },
                                modifier = Modifier.widthIn(max = 280.dp),
                            )
                        }
                    }
                }
                if (msg.text.isNotBlank()) {
                    Box {
                        Box(
                            modifier = Modifier.combinedClickable(
                                onClick = {},
                                onLongClick = { showUserMenu = true },
                            ),
                        ) {
                            ChatMessageBubble(isUser = true, text = msg.text)
                        }
                        DropdownMenu(expanded = showUserMenu, onDismissRequest = { showUserMenu = false }) {
                            DropdownMenuItem(
                                text = { Text("编辑后重发") },
                                leadingIcon = { Icon(Icons.Rounded.Edit, contentDescription = null) },
                                onClick = {
                                    showUserMenu = false
                                    onEditAndResend(msg)
                                },
                            )
                            DropdownMenuItem(
                                text = { Text("复制") },
                                leadingIcon = { Icon(Icons.Rounded.ContentCopy, contentDescription = null) },
                                onClick = {
                                    showUserMenu = false
                                    copyToClipboard(context, "miao_user_msg", msg.text)
                                },
                            )
                        }
                    }
                }
            }
        }
        LocalMessage.Role.Tool -> CollapsibleToolCard(title = msg.toolName ?: "工具调用", detail = msg.text)
        else -> {
            val scope = rememberCoroutineScope()
            val generated = remember(msg.id, msg.files, msg.text, agent.fileSyncRevision, agent.messages.size) {
                agent.generatedFiles(msg)
            }
            val assistantBitmaps = rememberLocalDecodedImages(msg.id, msg.images)
            val generatedImages = remember(generated) { generated.filter { it.isImage } }
            val hasDirectImageMatch = generatedImages.size == msg.images.size && generatedImages.isNotEmpty()
            Column(
                modifier = Modifier.fillMaxWidth(),
                horizontalAlignment = Alignment.Start,
                verticalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                ChatMessageBubble(
                    isUser = false,
                    text = msg.text,
                    showActions = msg.text.isNotBlank(),
                    onOpenSelectSheet = onOpenSelectSheet,
                    onOpenFileLink = { path ->
                        val rel = path.removePrefix(agent.workspace.absolutePath).trimStart('/', '\\')
                        agent.localDownloadedFile(rel)?.let(onPreviewFile)
                    },
                )
                if (assistantBitmaps.isNotEmpty()) {
                    LocalInlineImageStrip(
                        bitmaps = assistantBitmaps,
                        alignment = Alignment.Start,
                        modifier = Modifier.padding(start = 4.dp),
                        onTapIndex = { idx ->
                            val directFile = if (hasDirectImageMatch) generatedImages.getOrNull(idx) else null
                            if (directFile != null) {
                                onPreviewFile(directFile)
                            } else {
                                val b64 = msg.images.getOrNull(idx) ?: return@LocalInlineImageStrip
                                val imagePathHints = msg.files.filter { p ->
                                    val ext = p.substringAfterLast('.', "").lowercase(Locale.ROOT)
                                    ext in setOf("png", "jpg", "jpeg", "webp", "gif", "heic")
                                }
                                val preferredName = imagePathHints.getOrNull(idx)
                                scope.launch {
                                    val file = materializeInlinePreviewFile(context, "${msg.id}_$idx", b64, preferredName)
                                    if (file != null) onPreviewFile(file)
                                }
                            }
                        },
                    )
                }
                if (generated.isNotEmpty()) {
                    Column(
                        modifier = Modifier.padding(start = 4.dp),
                        verticalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        for (file in generated) {
                            val (icon, tint) = fileCardIconStyle(file.extension)
                            FileActionCard(
                                name = file.name,
                                extension = file.extension,
                                sizeText = formatFileSize(file.size),
                                icon = icon,
                                tint = tint,
                                onClick = { onPreviewFile(file) },
                                modifier = Modifier.widthIn(max = 320.dp),
                            )
                        }
                    }
                }
            }
        }
    }
}

private object LocalChatImageCache {
    private val cache = object : LruCache<String, ImageBitmap>(48) {}

    @Synchronized
    fun get(key: String): ImageBitmap? = cache.get(key)

    @Synchronized
    fun put(key: String, bitmap: ImageBitmap) {
        cache.put(key, bitmap)
    }
}

@Composable
private fun rememberLocalDecodedImages(
    messageId: String,
    encodedImages: List<String>,
): List<ImageBitmap> {
    if (encodedImages.isEmpty()) return emptyList()
    val keys = remember(messageId, encodedImages) {
        encodedImages.mapIndexed { idx, b64 -> "$messageId:$idx:${b64.length}:${b64.hashCode()}" }
    }
    var decoded by remember(keys) {
        mutableStateOf(keys.mapNotNull { LocalChatImageCache.get(it) })
    }
    LaunchedEffect(keys) {
        if (decoded.size == encodedImages.size) return@LaunchedEffect
        val loaded = withContext(Dispatchers.IO) {
            encodedImages.mapIndexedNotNull { idx, b64 ->
                val key = keys[idx]
                LocalChatImageCache.get(key)?.let { return@mapIndexedNotNull it }
                val bytes = LocalImageRenderer.decodeBase64OrNull(b64) ?: return@mapIndexedNotNull null
                val bmp = LocalImageRenderer.decodeSampledBitmap(bytes, 960)?.asImageBitmap()
                    ?: return@mapIndexedNotNull null
                LocalChatImageCache.put(key, bmp)
                bmp
            }
        }
        decoded = loaded
    }
    return decoded
}

private suspend fun materializeInlinePreviewFile(
    context: android.content.Context,
    key: String,
    b64: String,
    preferredName: String? = null,
): RemoteDownloadedFile? = withContext(Dispatchers.IO) {
    val bytes = LocalImageRenderer.decodeBase64OrNull(b64) ?: return@withContext null
    val isPng = bytes.size >= 4 &&
        bytes[0] == 0x89.toByte() &&
        bytes[1] == 0x50.toByte() &&
        bytes[2] == 0x4E.toByte() &&
        bytes[3] == 0x47.toByte()
    val ext = if (isPng) "png" else "jpg"
    val mime = if (isPng) "image/png" else "image/jpeg"
    val dir = File(context.cacheDir, "local_inline_images").apply { mkdirs() }
    val safeName = "image_${key.replace(Regex("[^A-Za-z0-9_-]"), "_").take(40)}.$ext"
    val out = File(dir, safeName)
    runCatching { out.writeBytes(bytes) }.onFailure { return@withContext null }
    val displayName = preferredName?.trim()?.substringAfterLast('/')?.takeIf { it.isNotEmpty() } ?: safeName
    RemoteDownloadedFile(
        remotePath = out.absolutePath,
        localFile = out,
        name = displayName,
        size = bytes.size.toLong(),
        mimeType = mime,
    )
}

@Composable
private fun LocalInlineImageStrip(
    bitmaps: List<ImageBitmap>,
    alignment: Alignment.Horizontal,
    onTapIndex: (Int) -> Unit,
    modifier: Modifier = Modifier,
) {
    val palette = LocalMiaoPalette.current
    if (bitmaps.size == 1) {
        val img = bitmaps.first()
        val ratio = (img.width.toFloat() / img.height.coerceAtLeast(1).toFloat()).coerceIn(0.6f, 1.8f)
        val shape = RoundedCornerShape(16.dp)
        Surface(
            shape = shape,
            border = BorderStroke(0.75.dp, palette.hairline),
            modifier = modifier.clip(shape).clickable { onTapIndex(0) },
        ) {
            Image(
                bitmap = img,
                contentDescription = "图片",
                contentScale = ContentScale.Crop,
                modifier = Modifier.widthIn(min = 140.dp, max = 240.dp).aspectRatio(ratio),
            )
        }
    } else {
        Column(
            horizontalAlignment = alignment,
            verticalArrangement = Arrangement.spacedBy(6.dp),
            modifier = modifier,
        ) {
            bitmaps.chunked(2).forEachIndexed { rowIdx, rowImgs ->
                Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                    rowImgs.forEachIndexed { colIdx, img ->
                        val itemIndex = rowIdx * 2 + colIdx
                        val shape = RoundedCornerShape(12.dp)
                        Surface(
                            shape = shape,
                            border = BorderStroke(0.75.dp, palette.hairline),
                            modifier = Modifier.clip(shape).clickable { onTapIndex(itemIndex) },
                        ) {
                            Image(
                                bitmap = img,
                                contentDescription = "图片",
                                contentScale = ContentScale.Crop,
                                modifier = Modifier.size(116.dp),
                            )
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun LocalFloatingComposer(
    agent: LocalAgent,
    draft: String,
    attachments: List<LocalDraftAttachment>,
    loadingAttachments: Boolean,
    speechActive: Boolean,
    focusRequester: FocusRequester,
    onDraftChange: (String) -> Unit,
    onRemoveAttachment: (String) -> Unit,
    onPickMedia: () -> Unit,
    onPickFiles: () -> Unit,
    onOpenConfig: () -> Unit,
    onStop: () -> Unit,
    onSpeech: () -> Unit,
    onCancelSpeech: () -> Unit,
    onSend: () -> Unit,
) {
    val palette = LocalMiaoPalette.current
    val hasInput = draft.trim().isNotEmpty() || attachments.isNotEmpty()
    var showAttachMenu by remember { mutableStateOf(false) }
    val localSlashSuggestions = remember(draft, agent.currentID) {
        val trimmed = draft.trim()
        if (!trimmed.startsWith("/") || trimmed.contains(" ")) emptyList()
        else buildList {
            add("/new" to "新建本地对话")
            add("/model" to "切换服务商与模型")
            if (agent.currentID != null) {
                add("/clear" to "清空当前对话内容")
                add("/archive" to "归档当前对话")
            }
        }.filter { it.first.startsWith(trimmed, ignoreCase = true) }
    }
    BackHandler(enabled = localSlashSuggestions.isNotEmpty()) {
        onDraftChange("")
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
        if (speechActive) {
            VoiceWaveformStrip(onFinish = onSpeech, onCancel = onCancelSpeech)
        }

        if (localSlashSuggestions.isNotEmpty()) {
            Surface(
                shape = RoundedCornerShape(16.dp),
                color = palette.cardBackground,
                border = BorderStroke(0.75.dp, palette.hairline),
                shadowElevation = 3.dp,
                modifier = Modifier.fillMaxWidth(),
            ) {
                Column(modifier = Modifier.fillMaxWidth()) {
                    localSlashSuggestions.forEachIndexed { idx, (cmd, desc) ->
                        if (idx > 0) HorizontalDivider(color = palette.hairline, modifier = Modifier.padding(horizontal = 12.dp))
                        Row(
                            modifier = Modifier
                                .fillMaxWidth()
                                .clickable {
                                    onDraftChange("")
                                    when (cmd) {
                                        "/new" -> agent.newSession()
                                        "/model" -> onOpenConfig()
                                        "/clear" -> agent.clear()
                                        "/archive" -> agent.currentID?.let { agent.archiveSession(it) }
                                    }
                                }
                                .padding(horizontal = 14.dp, vertical = 10.dp),
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(10.dp),
                        ) {
                            Text(cmd, fontSize = 14.sp, fontWeight = FontWeight.SemiBold, color = palette.accent)
                            Text(
                                desc,
                                fontSize = 13.sp,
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
                if (attachments.isNotEmpty() || loadingAttachments) {
                    LazyRow(
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        items(attachments, key = { it.id }) { att ->
                            LocalAttachmentChip(att = att, onRemove = { onRemoveAttachment(att.id) })
                        }
                        if (loadingAttachments) {
                            item("loading-att") {
                                Surface(
                                    shape = RoundedCornerShape(10.dp),
                                    color = palette.cardBackground,
                                    border = BorderStroke(0.75.dp, palette.hairline),
                                ) {
                                    Row(
                                        modifier = Modifier.padding(horizontal = 10.dp, vertical = 6.dp),
                                        verticalAlignment = Alignment.CenterVertically,
                                        horizontalArrangement = Arrangement.spacedBy(6.dp),
                                    ) {
                                        CircularProgressIndicator(strokeWidth = 2.dp, color = palette.accent, modifier = Modifier.size(13.dp))
                                        Text("处理附件…", fontSize = 12.sp, color = palette.secondaryText)
                                    }
                                }
                            }
                        }
                    }
                }

                Box(modifier = Modifier.fillMaxWidth().padding(top = 2.dp)) {
                    if (draft.isEmpty()) {
                        Text(
                            text = if (agent.ready) "给 miao 发消息…" else "先配置模型后即可开始对话…",
                            color = palette.tertiaryText,
                            fontSize = 15.5.sp,
                        )
                    }
                    BasicTextField(
                        value = draft,
                        onValueChange = onDraftChange,
                        textStyle = TextStyle(color = palette.primaryText, fontSize = 15.5.sp, lineHeight = 22.sp),
                        cursorBrush = SolidColor(palette.accent),
                        maxLines = 5,
                        modifier = Modifier.fillMaxWidth().focusRequester(focusRequester),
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
                            modifier = Modifier.size(32.dp).clip(CircleShape).clickable { showAttachMenu = true },
                        ) {
                            Icon(Icons.Rounded.Add, contentDescription = "添加附件", tint = palette.accent, modifier = Modifier.size(22.dp))
                        }
                        DropdownMenu(expanded = showAttachMenu, onDismissRequest = { showAttachMenu = false }) {
                            DropdownMenuItem(
                                text = { Text("相册图片 / 视频（最多 ${LocalImages.MAX_ATTACHMENTS} 个）") },
                                leadingIcon = { Icon(Icons.Rounded.Image, contentDescription = null) },
                                onClick = {
                                    showAttachMenu = false
                                    onPickMedia()
                                },
                            )
                            DropdownMenuItem(
                                text = { Text("选择文件（文档 / 代码 / 表格）") },
                                leadingIcon = { Icon(Icons.Rounded.AttachFile, contentDescription = null) },
                                onClick = {
                                    showAttachMenu = false
                                    onPickFiles()
                                },
                            )
                        }
                    }

                    Spacer(Modifier.weight(1f))

                    Surface(
                        shape = CircleShape,
                        color = palette.subtleFill,
                        modifier = Modifier.widthIn(max = 185.dp).clip(CircleShape).clickable(onClick = onOpenConfig),
                    ) {
                        Row(
                            modifier = Modifier.padding(horizontal = 9.dp, vertical = 5.dp),
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(4.dp),
                        ) {
                            Icon(Icons.Rounded.Memory, contentDescription = null, tint = palette.secondaryText, modifier = Modifier.size(13.dp))
                            Text(
                                text = agent.composerModelLabel,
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
                        modifier = Modifier.size(32.dp).clip(CircleShape).clickable(onClick = onSpeech),
                    ) {
                        Icon(
                            Icons.Rounded.Mic,
                            contentDescription = "语音输入",
                            tint = if (speechActive) palette.accent else palette.secondaryText,
                            modifier = Modifier.size(20.dp),
                        )
                    }

                    when {
                        agent.busy -> {
                            Surface(
                                shape = CircleShape,
                                color = palette.accent,
                                modifier = Modifier.size(34.dp).clip(CircleShape).clickable(onClick = onStop),
                            ) {
                                Box(contentAlignment = Alignment.Center) {
                                    Icon(Icons.Rounded.Stop, contentDescription = "停止生成", tint = Color.White, modifier = Modifier.size(16.dp))
                                }
                            }
                        }
                        hasInput -> {
                            Surface(
                                shape = CircleShape,
                                color = if (agent.ready) palette.accent else palette.tertiaryText,
                                modifier = Modifier.size(34.dp).clip(CircleShape).clickable(enabled = agent.ready, onClick = onSend),
                            ) {
                                Box(contentAlignment = Alignment.Center) {
                                    Icon(Icons.Rounded.ArrowUpward, contentDescription = "发送", tint = Color.White, modifier = Modifier.size(19.dp))
                                }
                            }
                        }
                        else -> {
                            Surface(
                                shape = CircleShape,
                                color = palette.accent,
                                modifier = Modifier.size(34.dp).clip(CircleShape).clickable(onClick = onSpeech),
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

@Composable
private fun LocalAttachmentChip(att: LocalDraftAttachment, onRemove: () -> Unit) {
    val palette = LocalMiaoPalette.current
    val thumb = remember(att.id, att.imageBase64) {
        att.imageBase64?.let { b64 ->
            val bytes = decodeStandardBase64OrNull(b64) ?: return@let null
            runCatching { BitmapFactory.decodeByteArray(bytes, 0, bytes.size)?.asImageBitmap() }.getOrNull()
        }
    }
    Surface(
        shape = RoundedCornerShape(12.dp),
        color = palette.cardBackground,
        border = BorderStroke(0.75.dp, palette.hairline),
    ) {
        Row(
            modifier = Modifier.padding(horizontal = 8.dp, vertical = 6.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            if (thumb != null) {
                Image(
                    bitmap = thumb,
                    contentDescription = att.name,
                    contentScale = ContentScale.Crop,
                    modifier = Modifier.size(28.dp).clip(RoundedCornerShape(6.dp)),
                )
            } else {
                Icon(
                    imageVector = when (att.kind) {
                        LocalDraftAttachment.Kind.Video -> Icons.Rounded.Videocam
                        LocalDraftAttachment.Kind.Image -> Icons.Rounded.Image
                        LocalDraftAttachment.Kind.File -> Icons.Rounded.AttachFile
                    },
                    contentDescription = null,
                    tint = palette.accent,
                    modifier = Modifier.size(16.dp),
                )
            }
            Text(
                text = att.name,
                fontSize = 12.sp,
                color = palette.primaryText,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier.widthIn(max = 120.dp),
            )
            Icon(
                Icons.Rounded.Close,
                contentDescription = "移除附件",
                tint = palette.secondaryText,
                modifier = Modifier.size(15.dp).clickable(onClick = onRemove),
            )
        }
    }
}

@Composable
private fun LocalSpeechCapture(
    currentDraft: String,
    onUpdateDraft: (String) -> Unit,
    onDone: () -> Unit,
) {
    val context = LocalContext.current
    val base = remember { currentDraft }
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
                val next = DictationText.merge(base, spoken)
                expected = next
                onUpdateDraft(next)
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

@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun LocalConfigSheet(
    agent: LocalAgent,
    onOpenBalance: (() -> Unit)? = null,
    onDismiss: () -> Unit,
) {
    val palette = LocalMiaoPalette.current
    val sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true)
    var editing by remember { mutableStateOf<LocalProvider?>(null) }
    var activeOAuthPreset by remember { mutableStateOf<LocalPreset?>(null) }
    var mcpDraft by rememberSaveable { mutableStateOf(agent.mcpURL.orEmpty()) }
    val scope = rememberCoroutineScope()

    LaunchedEffect(Unit) {
        launch { agent.refreshModelCatalog() }
        launch { agent.refreshActiveOAuthModels() }
    }

    ModalBottomSheet(
        onDismissRequest = onDismiss,
        sheetState = sheetState,
        containerColor = palette.groupedBackground,
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .navigationBarsPadding()
                .verticalScroll(rememberScrollState())
                .padding(horizontal = 16.dp)
                .padding(bottom = 24.dp),
            verticalArrangement = Arrangement.spacedBy(14.dp),
        ) {
            Text(
                "服务商与模型",
                fontSize = 18.sp,
                fontWeight = FontWeight.SemiBold,
                color = palette.primaryText,
                textAlign = TextAlign.Center,
                modifier = Modifier.fillMaxWidth(),
            )

            // Active provider, model, effort & speed switcher
            if (agent.providers.isNotEmpty()) {
                val activeProvider = agent.provider
                val modelOptions = remember(activeProvider, agent.catalogProviders) {
                    agent.mergedModelOptions(activeProvider)
                }
                val supportedEfforts = remember(activeProvider) {
                    agent.supportedReasoningEfforts(activeProvider)
                }
                val effortOptions = remember(supportedEfforts) {
                    listOf("" to "默认") + supportedEfforts.map { level ->
                        level to LocalAgent.reasoningEffortLabel(level)
                    }
                }
                val effectiveEffort = remember(activeProvider, supportedEfforts) {
                    agent.effectiveReasoningEffort(activeProvider)
                }
                val supportsTier = remember(activeProvider) { agent.supportsServiceTier(activeProvider) }
                val tierOptions = remember(activeProvider) {
                    agent.supportedServiceTiers(activeProvider).map { tier ->
                        tier to LocalAgent.serviceTierLabel(tier)
                    }
                }
                Surface(
                    shape = RoundedCornerShape(18.dp),
                    color = palette.cardBackground,
                    border = BorderStroke(0.75.dp, palette.hairline),
                    modifier = Modifier.fillMaxWidth(),
                ) {
                    Column {
                        ConfigDropdownRow(
                            label = "当前生效服务商",
                            currentText = activeProvider.name.ifBlank { "请选择" },
                            options = agent.providers.map {
                                it.id to "${it.name.ifBlank { "未命名" }} · ${agent.displayName(it.model, it)}"
                            },
                            selectedKey = agent.selectedID.orEmpty(),
                            onSelect = {
                                agent.select(it)
                                scope.launch { agent.refreshActiveOAuthModels() }
                            },
                        )
                        if (modelOptions.isNotEmpty()) {
                            HorizontalDivider(color = palette.hairline, modifier = Modifier.padding(horizontal = 16.dp))
                            ConfigDropdownRow(
                                label = "当前模型",
                                currentText = agent.displayName(activeProvider.model, activeProvider).ifBlank { activeProvider.model },
                                options = modelOptions.map { mid -> mid to agent.displayName(mid, activeProvider) },
                                selectedKey = activeProvider.model,
                                onSelect = { chosen ->
                                    val updated = activeProvider.copy(model = chosen)
                                    agent.save(updated.copy(reasoningEffort = agent.effectiveReasoningEffort(updated)))
                                },
                            )
                        }
                        if (supportedEfforts.isNotEmpty()) {
                            HorizontalDivider(color = palette.hairline, modifier = Modifier.padding(horizontal = 16.dp))
                            ConfigDropdownRow(
                                label = "思考力度",
                                currentText = LocalAgent.reasoningEffortLabel(effectiveEffort),
                                options = effortOptions,
                                selectedKey = effectiveEffort,
                                onSelect = { chosen -> agent.updateActiveReasoningEffort(chosen) },
                            )
                        }
                        if (supportsTier) {
                            HorizontalDivider(color = palette.hairline, modifier = Modifier.padding(horizontal = 16.dp))
                            ConfigDropdownRow(
                                label = "速度",
                                currentText = LocalAgent.serviceTierLabel(activeProvider.serviceTier),
                                options = tierOptions,
                                selectedKey = activeProvider.serviceTier,
                                onSelect = { chosen -> agent.updateActiveServiceTier(chosen) },
                            )
                        }
                        HorizontalDivider(color = palette.hairline, modifier = Modifier.padding(horizontal = 16.dp))
                        Row(
                            modifier = Modifier
                                .fillMaxWidth()
                                .clickable {
                                    scope.launch {
                                        agent.refreshModelCatalog(force = true)
                                        agent.refreshActiveOAuthModels()
                                    }
                                }
                                .padding(horizontal = 16.dp, vertical = 10.dp),
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(8.dp),
                        ) {
                            if (agent.catalogRefreshing) {
                                CircularProgressIndicator(strokeWidth = 2.dp, color = palette.accent, modifier = Modifier.size(14.dp))
                            } else {
                                Icon(Icons.Rounded.Refresh, contentDescription = null, tint = palette.accent, modifier = Modifier.size(16.dp))
                            }
                            Text(
                                text = if (agent.catalogRefreshing) "正在刷新实时模型目录…" else "刷新实时模型目录",
                                fontSize = 13.sp,
                                color = palette.accent,
                                fontWeight = FontWeight.Medium,
                            )
                        }
                        if (onOpenBalance != null) {
                            HorizontalDivider(color = palette.hairline, modifier = Modifier.padding(horizontal = 16.dp))
                            Row(
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .clickable(onClick = onOpenBalance)
                                    .padding(horizontal = 16.dp, vertical = 11.dp),
                                verticalAlignment = Alignment.CenterVertically,
                                horizontalArrangement = Arrangement.spacedBy(8.dp),
                            ) {
                                Icon(
                                    Icons.Rounded.AccountBalanceWallet,
                                    contentDescription = null,
                                    tint = palette.accent,
                                    modifier = Modifier.size(16.dp),
                                )
                                Text(
                                    text = "查看服务商余额与配额",
                                    fontSize = 13.5.sp,
                                    color = palette.primaryText,
                                    fontWeight = FontWeight.Medium,
                                )
                            }
                        }
                    }
                }
            }

            // OAuth one-tap login providers
            Surface(
                shape = RoundedCornerShape(18.dp),
                color = palette.cardBackground,
                border = BorderStroke(0.75.dp, palette.hairline),
                modifier = Modifier.fillMaxWidth(),
            ) {
                Column(Modifier.padding(vertical = 8.dp)) {
                    Text(
                        "一键账号登录（OAuth）",
                        fontSize = 13.sp,
                        fontWeight = FontWeight.SemiBold,
                        color = palette.secondaryText,
                        modifier = Modifier.padding(horizontal = 16.dp, vertical = 6.dp),
                    )
                    LocalPresets.oauthPresets.forEachIndexed { idx, preset ->
                        if (idx > 0) HorizontalDivider(color = palette.hairline, modifier = Modifier.padding(horizontal = 16.dp))
                        val linked = agent.providers.firstOrNull { it.authKind == preset.oauthKind && it.apiKey.isNotBlank() }
                        Row(
                            modifier = Modifier
                                .fillMaxWidth()
                                .clickable { activeOAuthPreset = preset }
                                .padding(horizontal = 16.dp, vertical = 12.dp),
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(10.dp),
                        ) {
                            Icon(
                                Icons.Rounded.Login,
                                contentDescription = null,
                                tint = if (linked != null) MiaoGreen else palette.accent,
                                modifier = Modifier.size(18.dp),
                            )
                            Column(Modifier.weight(1f)) {
                                Text(preset.name, fontSize = 14.5.sp, fontWeight = FontWeight.Medium, color = palette.primaryText)
                                Text(
                                    text = if (linked != null) {
                                        "已登录 · ${agent.displayName(linked.model, linked).ifBlank { linked.model }}"
                                    } else {
                                        "免填 API Key，点击使用账号授权登录"
                                    },
                                    fontSize = 12.sp,
                                    color = if (linked != null) MiaoGreen else palette.secondaryText,
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis,
                                )
                            }
                            Text(
                                text = if (linked != null) "重新登录" else "登录",
                                fontSize = 13.sp,
                                fontWeight = FontWeight.SemiBold,
                                color = palette.accent,
                            )
                        }
                    }
                }
            }

            // Saved providers card
            Surface(
                shape = RoundedCornerShape(18.dp),
                color = palette.cardBackground,
                border = BorderStroke(0.75.dp, palette.hairline),
                modifier = Modifier.fillMaxWidth(),
            ) {
                Column(Modifier.padding(vertical = 6.dp)) {
                    Row(
                        modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 8.dp),
                        horizontalArrangement = Arrangement.SpaceBetween,
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Text("已保存的服务商", fontSize = 13.sp, fontWeight = FontWeight.SemiBold, color = palette.secondaryText)
                        Text(
                            "+ 手动添加",
                            fontSize = 13.5.sp,
                            fontWeight = FontWeight.SemiBold,
                            color = palette.accent,
                            modifier = Modifier.clickable { editing = LocalProvider() },
                        )
                    }
                    if (agent.providers.isEmpty()) {
                        Text(
                            "暂无服务商，点击上方 OAuth 登录或下方 API Key 预设快速创建。",
                            fontSize = 13.5.sp,
                            color = palette.secondaryText,
                            modifier = Modifier.padding(horizontal = 16.dp, vertical = 10.dp),
                        )
                    } else {
                        agent.providers.forEachIndexed { idx, item ->
                            if (idx > 0) HorizontalDivider(color = palette.hairline, modifier = Modifier.padding(horizontal = 16.dp))
                            Row(
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .clickable {
                                        agent.select(item.id)
                                        scope.launch { agent.refreshActiveOAuthModels() }
                                    }
                                    .padding(horizontal = 16.dp, vertical = 12.dp),
                                verticalAlignment = Alignment.CenterVertically,
                                horizontalArrangement = Arrangement.spacedBy(10.dp),
                            ) {
                                Icon(
                                    Icons.Rounded.Key,
                                    contentDescription = null,
                                    tint = if (item.id == agent.selectedID) palette.accent else palette.secondaryText,
                                    modifier = Modifier.size(18.dp),
                                )
                                Column(Modifier.weight(1f)) {
                                    Text(item.name.ifBlank { "未命名" }, fontSize = 15.sp, fontWeight = FontWeight.Medium, color = palette.primaryText)
                                    Text(
                                        agent.displayName(item.model, item).ifBlank { item.baseURL },
                                        fontSize = 12.sp,
                                        color = palette.secondaryText,
                                        maxLines = 1,
                                        overflow = TextOverflow.Ellipsis,
                                    )
                                }
                                if (item.id == agent.selectedID) {
                                    Icon(Icons.Rounded.Check, contentDescription = null, tint = palette.accent, modifier = Modifier.size(18.dp))
                                }
                                Text(
                                    "编辑",
                                    fontSize = 13.sp,
                                    color = palette.accent,
                                    modifier = Modifier.clickable { editing = item }.padding(horizontal = 4.dp),
                                )
                            }
                        }
                    }
                }
            }

            // API Key presets strip
            Surface(
                shape = RoundedCornerShape(18.dp),
                color = palette.cardBackground,
                border = BorderStroke(0.75.dp, palette.hairline),
                modifier = Modifier.fillMaxWidth(),
            ) {
                Column(Modifier.padding(14.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                    Text("快速添加 API Key 服务商", fontSize = 13.sp, fontWeight = FontWeight.SemiBold, color = palette.secondaryText)
                    LazyRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        items(LocalPresets.apiKeyPresets) { preset ->
                            Surface(
                                shape = RoundedCornerShape(12.dp),
                                color = palette.subtleFill,
                                modifier = Modifier.clip(RoundedCornerShape(12.dp)).clickable {
                                    editing = LocalProvider(
                                        name = preset.name,
                                        baseURL = preset.baseURL,
                                        model = preset.defaultModel,
                                    )
                                },
                            ) {
                                Text(
                                    preset.name,
                                    fontSize = 13.sp,
                                    fontWeight = FontWeight.Medium,
                                    color = palette.primaryText,
                                    modifier = Modifier.padding(horizontal = 12.dp, vertical = 8.dp),
                                )
                            }
                        }
                    }
                }
            }

            // MCP card
            Surface(
                shape = RoundedCornerShape(18.dp),
                color = palette.cardBackground,
                border = BorderStroke(0.75.dp, palette.hairline),
                modifier = Modifier.fillMaxWidth(),
            ) {
                Column(Modifier.padding(14.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    Text("MCP 工具服务器（可选）", fontSize = 13.sp, fontWeight = FontWeight.SemiBold, color = palette.secondaryText)
                    OutlinedTextField(
                        value = mcpDraft,
                        onValueChange = { mcpDraft = it },
                        placeholder = { Text("https://mcp.example.com/sse") },
                        singleLine = true,
                        modifier = Modifier.fillMaxWidth(),
                    )
                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
                        TextButton(onClick = {
                            agent.setMcp(mcpDraft)
                        }) { Text("保存并刷新工具") }
                        if (agent.mcpTools.isNotEmpty()) {
                            Text("已发现 ${agent.mcpTools.size} 个工具", fontSize = 12.sp, color = MiaoGreen)
                        }
                    }
                }
            }

            BlueDoneButton("完成", modifier = Modifier.fillMaxWidth().height(50.dp), onClick = onDismiss)
        }
    }

    activeOAuthPreset?.let { preset ->
        when (preset.oauthKind) {
            LocalProvider.AuthKind.GithubCopilotOAuth,
            LocalProvider.AuthKind.OpenaiOAuth,
            -> DeviceOAuthDialog(preset = preset, agent = agent, onDismiss = { activeOAuthPreset = null })
            LocalProvider.AuthKind.CommandCodeOAuth ->
                CommandCodeOAuthDialog(preset = preset, agent = agent, onDismiss = { activeOAuthPreset = null })
            else -> activeOAuthPreset = null
        }
    }

    editing?.let { provider ->
        var name by remember(provider) { mutableStateOf(provider.name) }
        var baseURL by remember(provider) { mutableStateOf(provider.baseURL) }
        var apiKey by remember(provider) { mutableStateOf(provider.apiKey) }
        var model by remember(provider) { mutableStateOf(provider.model) }
        val exists = agent.providers.any { it.id == provider.id }
        val suggested = remember(provider, agent.catalogProviders) { agent.mergedModelOptions(provider) }

        AlertDialog(
            onDismissRequest = { editing = null },
            title = { Text(if (exists) "编辑服务商" else "添加服务商") },
            text = {
                Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    OutlinedTextField(value = name, onValueChange = { name = it }, label = { Text("名称") }, singleLine = true)
                    if (!provider.isOAuth) {
                        OutlinedTextField(value = baseURL, onValueChange = { baseURL = it }, label = { Text("Base URL") }, singleLine = true)
                        OutlinedTextField(
                            value = apiKey,
                            onValueChange = { apiKey = it },
                            label = { Text("API Key") },
                            singleLine = true,
                            visualTransformation = PasswordVisualTransformation(),
                        )
                    }
                    OutlinedTextField(value = model, onValueChange = { model = it }, label = { Text("模型 ID") }, singleLine = true)
                    if (suggested.isNotEmpty()) {
                        LazyRow(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                            items(suggested.take(12)) { mid ->
                                Surface(
                                    shape = RoundedCornerShape(10.dp),
                                    color = if (mid == model) palette.accent.copy(alpha = 0.16f) else palette.subtleFill,
                                    modifier = Modifier.clip(RoundedCornerShape(10.dp)).clickable { model = mid },
                                ) {
                                    Text(
                                        text = agent.displayName(mid, provider),
                                        fontSize = 11.5.sp,
                                        color = if (mid == model) palette.accent else palette.primaryText,
                                        modifier = Modifier.padding(horizontal = 8.dp, vertical = 5.dp),
                                    )
                                }
                            }
                        }
                    }
                }
            },
            confirmButton = {
                BlueDoneButton("保存") {
                    val saved = provider.copy(
                        name = name.trim(),
                        baseURL = baseURL.trim(),
                        apiKey = apiKey.trim(),
                        model = model.trim(),
                    )
                    agent.save(saved)
                    agent.select(saved.id)
                    editing = null
                }
            },
            dismissButton = {
                Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                    if (exists) {
                        TextButton(onClick = { agent.remove(provider.id); editing = null }) { Text("删除", color = MiaoRed) }
                    }
                    TextButton(onClick = { editing = null }) { Text("取消") }
                }
            },
        )
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun ProviderBalanceSheet(
    agent: LocalAgent,
    walletSnapshot: MiaoWalletSnapshot?,
    walletBusy: Boolean,
    walletError: String?,
    onRefreshWallet: () -> Unit,
    onOpenProviders: () -> Unit,
    onDismiss: () -> Unit,
) {
    val palette = LocalMiaoPalette.current
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true)
    var selectedProviderId by remember { mutableStateOf(agent.selectedID ?: agent.providers.firstOrNull()?.id) }

    val target = agent.providers.firstOrNull { it.id == selectedProviderId }
        ?: agent.providers.firstOrNull { it.id == agent.selectedID }
        ?: agent.providers.firstOrNull()

    fun displayName(item: LocalProvider): String {
        val trimmed = item.name.trim()
        if (trimmed.isNotEmpty()) return trimmed
        LocalPresets.matching(item)?.let { return it.name }
        return item.model.ifBlank { "未命名服务商" }
    }

    fun authTag(item: LocalProvider, kind: ProviderBalanceKind): String = when {
        kind == ProviderBalanceKind.MiaoWallet -> "官方钱包"
        item.isOAuth -> "OAuth"
        else -> "API Key"
    }

    fun refresh(item: LocalProvider, force: Boolean) {
        val kind = agent.balanceKind(item)
        if (kind == ProviderBalanceKind.MiaoWallet) {
            onRefreshWallet()
        } else {
            scope.launch { agent.refreshProviderBalance(item.id, force = force) }
        }
    }

    LaunchedEffect(target?.id) {
        val current = target ?: return@LaunchedEffect
        val kind = agent.balanceKind(current)
        if (kind == ProviderBalanceKind.MiaoWallet) {
            if (walletSnapshot == null) onRefreshWallet()
        } else {
            agent.refreshProviderBalance(current.id, force = false)
        }
    }

    ModalBottomSheet(
        onDismissRequest = onDismiss,
        sheetState = sheetState,
        containerColor = palette.groupedBackground,
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .navigationBarsPadding()
                .verticalScroll(rememberScrollState())
                .padding(horizontal = 16.dp)
                .padding(bottom = 24.dp),
            verticalArrangement = Arrangement.spacedBy(14.dp),
        ) {
            Text(
                "余额与配额",
                fontSize = 18.sp,
                fontWeight = FontWeight.SemiBold,
                color = palette.primaryText,
                textAlign = TextAlign.Center,
                modifier = Modifier.fillMaxWidth(),
            )

            if (agent.providers.isEmpty()) {
                Surface(
                    shape = RoundedCornerShape(18.dp),
                    color = palette.cardBackground,
                    border = BorderStroke(0.75.dp, palette.hairline),
                    modifier = Modifier.fillMaxWidth(),
                ) {
                    Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                        Text("尚未配置模型服务商", fontSize = 15.sp, fontWeight = FontWeight.SemiBold, color = palette.primaryText)
                        Text(
                            "登录 miao.biz 账号，或添加第三方 OAuth（GitHub Copilot / ChatGPT Plus / Command Code）与 API Key 后，即可在此查看余额与配额。",
                            fontSize = 13.sp,
                            color = palette.secondaryText,
                            lineHeight = 19.sp,
                        )
                    }
                }
            } else {
                if (agent.providers.size > 1) {
                    LazyRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        items(agent.providers, key = { it.id }) { item ->
                            val kind = agent.balanceKind(item)
                            val selected = item.id == target?.id
                            Surface(
                                shape = RoundedCornerShape(999.dp),
                                color = if (selected) palette.accent else palette.cardBackground,
                                border = if (selected) null else BorderStroke(0.75.dp, palette.hairline),
                                modifier = Modifier
                                    .clip(RoundedCornerShape(999.dp))
                                    .clickable {
                                        selectedProviderId = item.id
                                        refresh(item, force = false)
                                    },
                            ) {
                                Row(
                                    modifier = Modifier.padding(horizontal = 12.dp, vertical = 7.dp),
                                    verticalAlignment = Alignment.CenterVertically,
                                    horizontalArrangement = Arrangement.spacedBy(5.dp),
                                ) {
                                    Text(
                                        text = displayName(item),
                                        fontSize = 13.sp,
                                        fontWeight = if (selected) FontWeight.SemiBold else FontWeight.Normal,
                                        color = if (selected) Color.White else palette.primaryText,
                                        maxLines = 1,
                                    )
                                    Surface(
                                        shape = RoundedCornerShape(999.dp),
                                        color = if (selected) Color.White.copy(alpha = 0.22f) else palette.subtleFill,
                                    ) {
                                        Text(
                                            text = authTag(item, kind),
                                            fontSize = 10.sp,
                                            fontWeight = FontWeight.Medium,
                                            color = if (selected) Color.White else palette.secondaryText,
                                            modifier = Modifier.padding(horizontal = 6.dp, vertical = 2.dp),
                                        )
                                    }
                                }
                            }
                        }
                    }
                }

                if (target != null) {
                    val kind = agent.balanceKind(target)
                    val snap: ProviderBalanceSnapshot? = when {
                        kind == ProviderBalanceKind.MiaoWallet -> walletSnapshot?.let { ProviderBalance.fromMiaoWallet(it) }
                        agent.providerBalances[target.id] != null -> agent.providerBalances[target.id]
                        !ProviderBalance.supportsLiveQuery(kind) -> ProviderBalance.consoleOnlySnapshot(kind, target.baseURL)
                        else -> null
                    }
                    val loading = if (kind == ProviderBalanceKind.MiaoWallet) walletBusy else target.id in agent.providerBalanceLoading
                    val error = if (kind == ProviderBalanceKind.MiaoWallet) walletError else agent.providerBalanceErrors[target.id]
                    val billingUrl = snap?.billingUrl
                        ?: ProviderBalance.billingUrl(kind, target.baseURL, walletSnapshot?.topupUrl)
                    val billingTitle = snap?.billingButtonTitle ?: ProviderBalance.billingActionTitle(kind)

                    Surface(
                        shape = RoundedCornerShape(18.dp),
                        color = palette.cardBackground,
                        border = BorderStroke(0.75.dp, palette.hairline),
                        modifier = Modifier.fillMaxWidth(),
                    ) {
                        Column(
                            modifier = Modifier.padding(16.dp),
                            verticalArrangement = Arrangement.spacedBy(12.dp),
                        ) {
                            Row(
                                modifier = Modifier.fillMaxWidth(),
                                horizontalArrangement = Arrangement.SpaceBetween,
                                verticalAlignment = Alignment.Top,
                            ) {
                                Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                                    Row(
                                        verticalAlignment = Alignment.CenterVertically,
                                        horizontalArrangement = Arrangement.spacedBy(6.dp),
                                    ) {
                                        Text(
                                            text = displayName(target),
                                            fontSize = 16.sp,
                                            fontWeight = FontWeight.SemiBold,
                                            color = palette.primaryText,
                                        )
                                        Surface(
                                            shape = RoundedCornerShape(999.dp),
                                            color = palette.accent.copy(alpha = 0.14f),
                                        ) {
                                            Text(
                                                text = authTag(target, kind),
                                                fontSize = 10.5.sp,
                                                fontWeight = FontWeight.SemiBold,
                                                color = palette.accent,
                                                modifier = Modifier.padding(horizontal = 7.dp, vertical = 2.dp),
                                            )
                                        }
                                    }
                                    if (target.model.isNotBlank()) {
                                        Text(
                                            text = "当前模型：${agent.displayName(target.model, target)}",
                                            fontSize = 12.sp,
                                            color = palette.secondaryText,
                                        )
                                    }
                                }
                                if (kind == ProviderBalanceKind.MiaoWallet) {
                                    PricingWindowBadge(compact = false)
                                }
                            }

                            HorizontalDivider(color = palette.hairline)

                            if (loading && snap == null) {
                                Row(
                                    verticalAlignment = Alignment.CenterVertically,
                                    horizontalArrangement = Arrangement.spacedBy(10.dp),
                                    modifier = Modifier.padding(vertical = 8.dp),
                                ) {
                                    CircularProgressIndicator(strokeWidth = 2.dp, color = palette.accent, modifier = Modifier.size(18.dp))
                                    Text("正在查询实时余额与配额…", fontSize = 13.5.sp, color = palette.secondaryText)
                                }
                            } else if (snap != null) {
                                Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                                    Text(snap.headlineLabel, fontSize = 12.sp, color = palette.secondaryText)
                                    Text(
                                        text = snap.headlineValue,
                                        fontSize = 28.sp,
                                        fontWeight = FontWeight.Bold,
                                        color = palette.primaryText,
                                    )
                                    snap.usedFraction?.let { fraction ->
                                        LinearProgressIndicator(
                                            progress = { fraction.coerceIn(0f, 1f) },
                                            color = if (fraction >= 0.85f) MiaoRed else MiaoOrange,
                                            trackColor = palette.groupedBackground,
                                            modifier = Modifier
                                                .fillMaxWidth()
                                                .height(6.dp)
                                                .clip(RoundedCornerShape(3.dp)),
                                        )
                                    }
                                    Text(snap.detailSummary, fontSize = 12.5.sp, color = palette.secondaryText)

                                    if (snap.items.isNotEmpty()) {
                                        Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                                            snap.items.forEach { row ->
                                                Surface(
                                                    shape = RoundedCornerShape(12.dp),
                                                    color = palette.groupedBackground,
                                                    modifier = Modifier.fillMaxWidth(),
                                                ) {
                                                    Column(
                                                        modifier = Modifier.padding(10.dp),
                                                        verticalArrangement = Arrangement.spacedBy(4.dp),
                                                    ) {
                                                        Row(
                                                            modifier = Modifier.fillMaxWidth(),
                                                            horizontalArrangement = Arrangement.SpaceBetween,
                                                        ) {
                                                            Text(row.label, fontSize = 13.sp, color = palette.secondaryText)
                                                            Text(
                                                                row.value,
                                                                fontSize = 13.sp,
                                                                fontWeight = FontWeight.SemiBold,
                                                                color = palette.primaryText,
                                                            )
                                                        }
                                                        row.progress?.let { p ->
                                                            LinearProgressIndicator(
                                                                progress = { p.coerceIn(0f, 1f) },
                                                                color = if (p >= 0.85f) MiaoRed else palette.accent,
                                                                trackColor = palette.cardBackground,
                                                                modifier = Modifier
                                                                    .fillMaxWidth()
                                                                    .height(5.dp)
                                                                    .clip(RoundedCornerShape(3.dp)),
                                                            )
                                                        }
                                                        row.note?.takeIf(String::isNotBlank)?.let { note ->
                                                            Text(note, fontSize = 11.5.sp, color = palette.secondaryText)
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            } else {
                                Text(
                                    "点击下方「刷新余额」查询当前服务商的实时额度。",
                                    fontSize = 13.5.sp,
                                    color = palette.secondaryText,
                                )
                            }

                            if (!error.isNullOrBlank()) {
                                Surface(
                                    shape = RoundedCornerShape(12.dp),
                                    color = MiaoRed.copy(alpha = 0.08f),
                                    modifier = Modifier.fillMaxWidth(),
                                ) {
                                    Text(
                                        text = error,
                                        fontSize = 12.5.sp,
                                        color = MiaoRed,
                                        modifier = Modifier.padding(10.dp),
                                    )
                                }
                            }

                            Row(
                                modifier = Modifier.fillMaxWidth(),
                                horizontalArrangement = Arrangement.spacedBy(10.dp),
                            ) {
                                if (ProviderBalance.supportsLiveQuery(kind)) {
                                    OutlinedButton(
                                        onClick = { refresh(target, force = true) },
                                        enabled = !loading,
                                        shape = RoundedCornerShape(12.dp),
                                        modifier = Modifier.weight(1f),
                                    ) {
                                        if (loading) {
                                            CircularProgressIndicator(
                                                strokeWidth = 2.dp,
                                                color = palette.accent,
                                                modifier = Modifier.size(14.dp),
                                            )
                                        } else {
                                            Icon(Icons.Rounded.Refresh, contentDescription = null, modifier = Modifier.size(16.dp))
                                        }
                                        Spacer(Modifier.size(6.dp))
                                        Text(if (loading) "查询中…" else "刷新余额", maxLines = 1)
                                    }
                                }
                                if (!billingUrl.isNullOrBlank()) {
                                    BlueDoneButton(
                                        label = billingTitle,
                                        modifier = Modifier.weight(1.25f),
                                    ) {
                                        runCatching {
                                            context.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(billingUrl)))
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }

            Surface(
                shape = RoundedCornerShape(16.dp),
                color = palette.cardBackground,
                border = BorderStroke(0.75.dp, palette.hairline),
                modifier = Modifier
                    .fillMaxWidth()
                    .clip(RoundedCornerShape(16.dp))
                    .clickable(onClick = onOpenProviders),
            ) {
                Row(
                    modifier = Modifier.padding(horizontal = 16.dp, vertical = 14.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(10.dp),
                ) {
                    Icon(Icons.Rounded.Tune, contentDescription = null, tint = palette.accent, modifier = Modifier.size(18.dp))
                    Text(
                        "管理服务商与 OAuth 登录",
                        fontSize = 14.5.sp,
                        fontWeight = FontWeight.Medium,
                        color = palette.primaryText,
                        modifier = Modifier.weight(1f),
                    )
                    Icon(Icons.Rounded.OpenInNew, contentDescription = null, tint = palette.secondaryText, modifier = Modifier.size(16.dp))
                }
            }
        }
    }
}

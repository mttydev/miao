package dev.miao.app.ui

import android.content.Context
import android.content.Intent
import android.net.Uri
import androidx.activity.ComponentActivity
import androidx.activity.compose.BackHandler
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Add
import androidx.compose.material.icons.rounded.ChevronRight
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material.icons.rounded.CreateNewFolder
import androidx.compose.material.icons.rounded.Delete
import androidx.compose.material.icons.rounded.DesktopWindows
import androidx.compose.material.icons.rounded.ExpandMore
import androidx.compose.material.icons.rounded.Folder
import androidx.compose.material.icons.rounded.Key
import androidx.compose.material.icons.rounded.MenuBook
import androidx.compose.material.icons.rounded.MoreVert
import androidx.compose.material.icons.rounded.Palette
import androidx.compose.material.icons.rounded.QrCodeScanner
import androidx.compose.material.icons.rounded.Refresh
import androidx.compose.material.icons.rounded.Search
import androidx.compose.material.icons.rounded.Settings
import androidx.compose.material.icons.rounded.Terminal
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DrawerValue
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.ModalDrawerSheet
import androidx.compose.material3.ModalNavigationDrawer
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Switch
import androidx.compose.material3.SwitchDefaults
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.rememberDrawerState
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.RectangleShape
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import dev.miao.app.AppModel
import dev.miao.app.HostClient
import dev.miao.app.KeepAlive
import dev.miao.app.SessionSummary
import dev.miao.app.TaskNotifier
import dev.miao.app.local.LocalAgent
import dev.miao.app.local.LocalSession
import dev.miao.app.local.LocalSessionGroup
import kotlinx.coroutines.launch

@Composable
fun MiaoRoot(model: AppModel) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val palette = LocalMiaoPalette.current
    val agent = remember { LocalAgent(context, scope) }
    val drawerState = rememberDrawerState(DrawerValue.Closed)

    var showSettings by rememberSaveable { mutableStateOf(false) }
    var showGuide by rememberSaveable { mutableStateOf(false) }
    var showAppearance by rememberSaveable { mutableStateOf(false) }
    var showLocalConfig by rememberSaveable { mutableStateOf(false) }
    var showAccount by rememberSaveable { mutableStateOf(false) }
    var showPairing by rememberSaveable { mutableStateOf(false) }
    var showKeepAlive by rememberSaveable { mutableStateOf(true) }
    var pairingLink by rememberSaveable { mutableStateOf("") }
    var providersHost by remember { mutableStateOf<HostClient?>(null) }
    var folderPickerHost by remember { mutableStateOf<HostClient?>(null) }
    var openSession by remember { mutableStateOf<Pair<HostClient, SessionSummary>?>(null) }
    var closeTarget by remember { mutableStateOf<Pair<HostClient, SessionSummary>?>(null) }
    var deleteHostTarget by remember { mutableStateOf<Pair<String, String>?>(null) }
    var deleteHostError by remember { mutableStateOf<String?>(null) }

    LaunchedEffect(model.incomingPairLink) {
        val link = model.incomingPairLink ?: return@LaunchedEffect
        pairingLink = link
        showPairing = true
        model.incomingPairLink = null
    }

    LaunchedEffect(openSession, agent.currentID) {
        TaskNotifier.activeLocalSessionId = agent.currentID
        TaskNotifier.activeRemoteHostId = openSession?.first?.record?.id?.toString()
        TaskNotifier.activeRemoteSessionId = openSession?.second?.id
    }

    LaunchedEffect(model.incomingLocalSessionID) {
        val targetId = model.incomingLocalSessionID ?: return@LaunchedEffect
        model.incomingLocalSessionID = null
        showSettings = false
        showGuide = false
        openSession = null
        agent.selectSession(targetId)
        scope.launch { drawerState.close() }
    }

    LaunchedEffect(model.incomingRemoteSession, model.hosts.size) {
        val target = model.incomingRemoteSession ?: return@LaunchedEffect
        val (hostIdStr, sessionId) = target
        val client = model.clients.entries.firstOrNull { it.key.toString() == hostIdStr }?.value ?: return@LaunchedEffect
        val summary = client.lists.values.flatten().firstOrNull { it.id == sessionId }
            ?: SessionSummary(
                id = sessionId,
                title = sessionId,
                projectID = "mtty",
                archived = false,
                pinned = false,
                active = true,
            )
        model.incomingRemoteSession = null
        showSettings = false
        showGuide = false
        openSession = client to summary
        scope.launch { drawerState.close() }
    }

    var hadAccountSignedIn by remember { mutableStateOf(false) }
    LaunchedEffect(model.accountSignedIn) {
        if (model.accountSignedIn) {
            hadAccountSignedIn = true
            ThemePrefs.setRemoteEnabled(context, true)
            agent.bindAccountSync(
                accountKeyProvider = { model.currentAccountSyncKey() },
                transport = { since, groups, sessions -> model.syncChatHistory(since, groups, sessions) },
                fileTransport = object : LocalAgent.ChatFileSyncTransport {
                    override suspend fun existingFiles(hashes: List<String>): Set<String> =
                        model.existingChatFiles(hashes)

                    override suspend fun uploadFile(sha256: String, name: String, mimeType: String, data: ByteArray): Boolean =
                        model.uploadChatFile(sha256, name, mimeType, data)

                    override suspend fun downloadFile(sha256: String): ByteArray? =
                        model.downloadChatFile(sha256)
                },
            )
            agent.syncAccountChats(forceFull = false)
        } else {
            agent.bindAccountSync(null, null)
            if (hadAccountSignedIn) {
                hadAccountSignedIn = false
                agent.removeManagedMiaoWallet()
            }
        }
    }

    LaunchedEffect(model.accountSignedIn, model.chatSyncTrigger) {
        if (model.accountSignedIn && model.chatSyncTrigger > 0) {
            agent.syncAccountChats(forceFull = false)
        }
    }

    LaunchedEffect(model.accountSignedIn) {
        if (!model.accountSignedIn) return@LaunchedEffect
        while (true) {
            kotlinx.coroutines.delay(60_000L)
            agent.syncAccountChats(forceFull = false)
        }
    }

    LaunchedEffect(model.walletSnapshot) {
        val snap = model.walletSnapshot
        if (snap != null) {
            agent.applyManagedMiaoWallet(snap)
        }
    }

    BackHandler(enabled = showGuide || showSettings || drawerState.isOpen || openSession != null) {
        when {
            showGuide -> showGuide = false
            showSettings -> showSettings = false
            drawerState.isOpen -> scope.launch { drawerState.close() }
            openSession != null -> scope.launch { drawerState.open() }
        }
    }

    when {
        showGuide -> UserGuideScreen(onClose = { showGuide = false })
        showSettings -> SettingsScreen(
            model = model,
            agent = agent,
            onOpenAccount = { showAccount = true },
            onOpenPairing = { showPairing = true },
            onOpenProviders = { providersHost = it },
            onOpenLocalProviders = { showSettings = false; openSession = null; showLocalConfig = true },
            onOpenArchivedSession = { id -> showSettings = false; openSession = null; agent.selectSession(id) },
            onOpenGuide = { showGuide = true },
            onClose = { showSettings = false },
        )
        else -> {
            ModalNavigationDrawer(
                drawerState = drawerState,
                drawerContent = {
                    ModalDrawerSheet(
                        drawerShape = RectangleShape,
                        drawerContainerColor = palette.drawerBackground,
                        windowInsets = WindowInsets(0, 0, 0, 0),
                        modifier = Modifier.width(322.dp).fillMaxHeight(),
                    ) {
                        Box(Modifier.fillMaxSize()) {
                            IosAlignedSessionDrawer(
                                model = model,
                                agent = agent,
                                activeSessionID = openSession?.second?.id,
                                onSelectLocal = { id ->
                                    openSession = null
                                    agent.selectSession(id)
                                    scope.launch { drawerState.close() }
                                },
                                onSelectRemote = { client, summary ->
                                    openSession = client to summary
                                    scope.launch { drawerState.close() }
                                },
                                onNewRemoteTerminal = { client ->
                                    folderPickerHost = client
                                    scope.launch { drawerState.close() }
                                },
                                onRequestCloseRemote = { client, summary ->
                                    closeTarget = client to summary
                                },
                                onRequestDeleteHost = { hostID, hostName ->
                                    deleteHostTarget = hostID to hostName
                                },
                                onOpenProviders = {
                                    openSession = null
                                    scope.launch { drawerState.close() }
                                    showLocalConfig = true
                                },
                                onOpenAppearance = {
                                    scope.launch { drawerState.close() }
                                    showAppearance = true
                                },
                                onOpenSettings = {
                                    scope.launch { drawerState.close() }
                                    showSettings = true
                                },
                                onOpenGuide = {
                                    scope.launch { drawerState.close() }
                                    showGuide = true
                                },
                                onOpenAccount = {
                                    scope.launch { drawerState.close() }
                                    showAccount = true
                                },
                                onOpenPairing = {
                                    scope.launch { drawerState.close() }
                                    showPairing = true
                                },
                                onToggleRemote = { enabled ->
                                    ThemePrefs.setRemoteEnabled(context, enabled)
                                    if (enabled) {
                                        if (model.accountSignedIn) {
                                            model.connectAccountDevices()
                                        } else {
                                            model.startOAuthSignIn("", "github") { authUrl ->
                                                if (!launchOAuthTab(context, authUrl)) {
                                                    ThemePrefs.setRemoteEnabled(context, false)
                                                    showAccount = true
                                                }
                                            }
                                        }
                                    } else {
                                        openSession = null
                                    }
                                },
                            )
                            Box(
                                modifier = Modifier
                                    .align(Alignment.CenterEnd)
                                    .fillMaxHeight()
                                    .width(0.5.dp)
                                    .background(palette.hairline),
                            )
                        }
                    }
                },
            ) {
                Column(Modifier.fillMaxSize().background(palette.canvas)) {
                    val bannerActivity = context as? ComponentActivity
                    val keepAliveVisible = showKeepAlive && bannerActivity != null && KeepAlive.shouldRemind(context)
                    if (keepAliveVisible && bannerActivity != null) {
                        KeepAliveBanner(bannerActivity, onDismiss = { showKeepAlive = false })
                    }
                    Box(Modifier.weight(1f)) {
                        val active = openSession
                        if (active != null) {
                            val liveSummary = active.first.lists.values.flatten()
                                .firstOrNull { it.id == active.second.id }
                                ?: active.second
                            val remote = remember(active.first, liveSummary.id) { active.first.session(liveSummary) }
                            SessionScreen(
                                remote = remote,
                                onBack = { scope.launch { drawerState.open() } },
                                onNewTerminal = { folderPickerHost = active.first },
                                onClosed = { openSession = null },
                                applyStatusBarPadding = !keepAliveVisible,
                            )
                        } else {
                            LocalScreen(
                                agent = agent,
                                walletSnapshot = model.walletSnapshot,
                                walletBusy = model.walletBusy,
                                walletError = model.walletError,
                                onRefreshWallet = { model.syncMiaoWallet() },
                                onOpenDrawer = { scope.launch { drawerState.open() } },
                                onOpenSettings = { showSettings = true },
                                onOpenAppearance = { showAppearance = true },
                                onOpenConfigExternal = showLocalConfig,
                                onConfigClosed = { showLocalConfig = false },
                                applyStatusBarPadding = !keepAliveVisible,
                            )
                        }
                    }
                }
            }
        }
    }

    if (showAppearance) {
        AppearanceBottomSheet(onDismiss = { showAppearance = false })
    }

    if (showAccount) AccountDialog(model, onDismiss = { showAccount = false })
    if (showPairing) {
        PairingDialog(
            model = model,
            initialLink = pairingLink,
            onDismiss = { showPairing = false; model.cancelPairing() },
        )
    }
    providersHost?.let { client -> ProvidersDialog(client, onDismiss = { providersHost = null }) }
    folderPickerHost?.let { client ->
        FolderPickerDialog(
            client = client,
            onCreated = { createdID ->
                if (createdID != null) {
                    val found = client.lists.values.flatten().firstOrNull { it.id == createdID }
                    if (found != null) openSession = client to found
                }
            },
            onDismiss = { folderPickerHost = null },
        )
    }

    closeTarget?.let { (client, summary) ->
        AlertDialog(
            onDismissRequest = { closeTarget = null },
            title = { Text(if (summary.isTerminal) "关闭电脑端终端标签页" else "永久删除会话") },
            text = {
                Text(
                    if (summary.isTerminal) "将关闭电脑 mtty 中对应的终端标签页，页面内正在运行的进程也会停止。"
                    else "确定永久删除「${summary.title}」吗？",
                )
            },
            confirmButton = {
                Button(
                    colors = ButtonDefaults.buttonColors(containerColor = MiaoRed),
                    onClick = {
                        closeTarget = null
                        scope.launch {
                            val ok = client.closeOrRemoveSession(summary)
                            if (ok && openSession?.second?.id == summary.id) openSession = null
                        }
                    },
                ) { Text(if (summary.isTerminal) "关闭页面" else "永久删除") }
            },
            dismissButton = { TextButton(onClick = { closeTarget = null }) { Text("取消") } },
        )
    }

    deleteHostTarget?.let { (hostID, hostName) ->
        AlertDialog(
            onDismissRequest = { deleteHostTarget = null },
            title = { Text("删除离线电脑「$hostName」？") },
            text = { Text("将从当前账号的远程控制列表中永久移除这台离线电脑。如后续仍需使用，在电脑端重新登录即可。") },
            confirmButton = {
                Button(
                    colors = ButtonDefaults.buttonColors(containerColor = MiaoRed),
                    onClick = {
                        deleteHostTarget = null
                        if (openSession?.first?.record?.host?.target?.hostID == hostID) {
                            openSession = null
                        }
                        scope.launch {
                            val err = model.revokeAccountHost(hostID)
                            if (err != null) deleteHostError = err
                        }
                    },
                ) { Text("删除") }
            },
            dismissButton = { TextButton(onClick = { deleteHostTarget = null }) { Text("取消") } },
        )
    }

    deleteHostError?.let { err ->
        AlertDialog(
            onDismissRequest = { deleteHostError = null },
            title = { Text("删除失败") },
            text = { Text(err) },
            confirmButton = { TextButton(onClick = { deleteHostError = null }) { Text("知道了") } },
        )
    }
}

@Composable
private fun IosAlignedSessionDrawer(
    model: AppModel,
    agent: LocalAgent,
    activeSessionID: String?,
    onSelectLocal: (String) -> Unit,
    onSelectRemote: (HostClient, SessionSummary) -> Unit,
    onNewRemoteTerminal: (HostClient) -> Unit,
    onRequestCloseRemote: (HostClient, SessionSummary) -> Unit,
    onRequestDeleteHost: (hostID: String, hostName: String) -> Unit,
    onOpenProviders: () -> Unit,
    onOpenAppearance: () -> Unit,
    onOpenSettings: () -> Unit,
    onOpenGuide: () -> Unit,
    onOpenAccount: () -> Unit,
    onOpenPairing: () -> Unit,
    onToggleRemote: (Boolean) -> Unit,
) {
    val palette = LocalMiaoPalette.current
    val context = LocalContext.current
    val prefs = remember { context.getSharedPreferences("miao_sidebar", Context.MODE_PRIVATE) }

    var searching by rememberSaveable { mutableStateOf(false) }
    var query by rememberSaveable { mutableStateOf("") }
    var creatingGroup by rememberSaveable { mutableStateOf(false) }
    var newGroupName by rememberSaveable { mutableStateOf("") }
    var collapsedKeys by remember {
        mutableStateOf(prefs.getStringSet("collapsed", emptySet())?.toSet().orEmpty())
    }

    fun toggleCollapse(key: String) {
        val next = if (collapsedKeys.contains(key)) collapsedKeys - key else collapsedKeys + key
        collapsedKeys = next
        prefs.edit().putStringSet("collapsed", next).apply()
    }

    val trimmedQuery = query.trim()
    val sortOrder = ThemePrefs.localSessionSortOrder
    val searchFocusRequester = remember { FocusRequester() }
    LaunchedEffect(searching) {
        if (searching) {
            kotlinx.coroutines.delay(80)
            runCatching { searchFocusRequester.requestFocus() }
        }
    }
    BackHandler(enabled = searching) {
        searching = false
        query = ""
    }
    val filteredLocal = remember(agent.sessions, trimmedQuery, sortOrder) {
        val active = agent.activeSessions
        val base = if (trimmedQuery.isEmpty()) active
        else active.filter { s ->
            s.title.contains(trimmedQuery, ignoreCase = true) ||
                s.messages.any { it.text.contains(trimmedQuery, ignoreCase = true) }
        }
        when (sortOrder) {
            LocalSessionSortOrder.LAST_INPUT -> base.sortedByDescending { it.effectiveLastInput }
            LocalSessionSortOrder.CREATED -> base.sortedByDescending { it.effectiveCreated }
            LocalSessionSortOrder.TITLE -> base.sortedBy { it.title.ifBlank { "新对话" }.lowercase() }
        }
    }
    val remoteVisible = ThemePrefs.remoteEnabled && (model.accountSignedIn || model.hosts.isNotEmpty())

    Column(
        modifier = Modifier
            .fillMaxSize()
            .statusBarsPadding()
            .navigationBarsPadding(),
    ) {
        // iOS-identical Drawer Header: CatMark(38dp) + 30sp bold miao + circular [New Group] & [Search]
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = 18.dp)
                .padding(top = 12.dp, bottom = 12.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                MiaoCatMark(size = 38.dp)
                Text(
                    text = "miao",
                    fontSize = 29.sp,
                    fontWeight = FontWeight.Bold,
                    color = palette.primaryText,
                )
            }
            Spacer(Modifier.weight(1f))
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                Box(
                    contentAlignment = Alignment.Center,
                    modifier = Modifier
                        .size(38.dp)
                        .clip(CircleShape)
                        .background(palette.subtleFill)
                        .clickable { newGroupName = ""; creatingGroup = true },
                ) {
                    Icon(Icons.Rounded.CreateNewFolder, contentDescription = "新建分组", tint = palette.primaryText, modifier = Modifier.size(19.dp))
                }
                Box(
                    contentAlignment = Alignment.Center,
                    modifier = Modifier
                        .size(38.dp)
                        .clip(CircleShape)
                        .background(if (searching) palette.accent.copy(alpha = 0.14f) else palette.subtleFill)
                        .clickable { searching = !searching; if (!searching) query = "" },
                ) {
                    Icon(
                        Icons.Rounded.Search,
                        contentDescription = "搜索会话",
                        tint = if (searching) palette.accent else palette.primaryText,
                        modifier = Modifier.size(20.dp),
                    )
                }
            }
        }

        AnimatedVisibility(visible = searching) {
            Surface(
                shape = RoundedCornerShape(10.dp),
                color = palette.subtleFill,
                modifier = Modifier.fillMaxWidth().padding(horizontal = 18.dp).padding(bottom = 10.dp),
            ) {
                Row(
                    modifier = Modifier.padding(horizontal = 10.dp, vertical = 8.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                    Icon(Icons.Rounded.Search, contentDescription = null, tint = palette.secondaryText, modifier = Modifier.size(16.dp))
                    Box(Modifier.weight(1f)) {
                        if (query.isEmpty()) Text("搜索会话或分组", fontSize = 14.sp, color = palette.tertiaryText)
                        BasicTextField(
                            value = query,
                            onValueChange = { query = it },
                            singleLine = true,
                            textStyle = TextStyle(color = palette.primaryText, fontSize = 14.sp),
                            cursorBrush = SolidColor(palette.accent),
                            modifier = Modifier.fillMaxWidth().focusRequester(searchFocusRequester),
                        )
                    }
                    if (query.isNotEmpty()) {
                        Icon(
                            Icons.Rounded.Close,
                            contentDescription = "清除",
                            tint = palette.secondaryText,
                            modifier = Modifier.size(16.dp).clickable { query = "" },
                        )
                    }
                }
            }
        }

        // 4 Quick Navigation Rows matching iOS SessionDrawer
        Column(Modifier.padding(horizontal = 8.dp)) {
            DrawerActionRow("服务商与模型", Icons.Rounded.Key, onOpenProviders)
            DrawerActionRow("外观", Icons.Rounded.Palette, onOpenAppearance)
            DrawerActionRow("设置", Icons.Rounded.Settings, onOpenSettings)
            DrawerActionRow("使用手册", Icons.Rounded.MenuBook, onOpenGuide)
        }

        HorizontalDivider(color = palette.hairline, modifier = Modifier.padding(horizontal = 18.dp, vertical = 8.dp))

        // Scrollable Remote Computers + Local Sessions Tree
        LazyColumn(
            modifier = Modifier.weight(1f).fillMaxWidth(),
            contentPadding = PaddingValues(horizontal = 10.dp, vertical = 4.dp),
            verticalArrangement = Arrangement.spacedBy(2.dp),
        ) {
            if (ThemePrefs.remoteEnabled && !model.accountSignedIn && model.hosts.isEmpty()) {
                item("remote-signin-prompt") {
                    Surface(
                        shape = RoundedCornerShape(14.dp),
                        color = palette.cardBackground,
                        border = BorderStroke(0.75.dp, palette.hairline),
                        modifier = Modifier
                            .fillMaxWidth()
                            .padding(horizontal = 6.dp, vertical = 6.dp)
                            .clip(RoundedCornerShape(14.dp))
                            .clickable(enabled = !model.accountBusy) { onToggleRemote(true) },
                    ) {
                        Column(
                            modifier = Modifier.padding(12.dp),
                            verticalArrangement = Arrangement.spacedBy(4.dp),
                        ) {
                            Text(
                                if (model.accountBusy) "正在跳转 GitHub 登录…" else "使用 GitHub 登录连接电脑",
                                fontSize = 13.5.sp,
                                fontWeight = FontWeight.SemiBold,
                                color = palette.accent,
                            )
                            Text(
                                "手机和电脑登录同一 GitHub 账号，默认通过 mhub 自动发现并连接",
                                fontSize = 11.5.sp,
                                lineHeight = 16.sp,
                                color = palette.secondaryText,
                            )
                        }
                    }
                }
            }

            if (remoteVisible) {
                item("remote-header") {
                    Row(
                        modifier = Modifier.fillMaxWidth().padding(horizontal = 10.dp, vertical = 6.dp),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.SpaceBetween,
                    ) {
                        Text("远程电脑", fontSize = 12.sp, fontWeight = FontWeight.SemiBold, color = palette.secondaryText)
                        Row(horizontalArrangement = Arrangement.spacedBy(10.dp), verticalAlignment = Alignment.CenterVertically) {
                            Icon(
                                Icons.Rounded.Refresh,
                                contentDescription = "刷新电脑列表",
                                tint = palette.secondaryText,
                                modifier = Modifier.size(17.dp).clickable {
                                    model.connectAccountDevices()
                                },
                            )
                            Icon(
                                Icons.Rounded.QrCodeScanner,
                                contentDescription = "扫码配对",
                                tint = palette.accent,
                                modifier = Modifier.size(17.dp).clickable(onClick = onOpenPairing),
                            )
                        }
                    }
                }

                if (model.hosts.isEmpty()) {
                    item("no-hosts") {
                        Text(
                            if (model.accountBusy) "正在从 mhub 同步电脑列表…" else "已登录 mhub，暂未发现在线电脑。请在电脑端登录同一 GitHub 账号后点右上角刷新。",
                            fontSize = 12.5.sp,
                            color = palette.secondaryText,
                            modifier = Modifier.padding(horizontal = 12.dp, vertical = 6.dp),
                        )
                    }
                }

                for (record in model.hosts) {
                    val client = model.hostClient(record.id) ?: continue
                    val hostKey = "host:${record.id}"
                    val hostExpanded = !collapsedKeys.contains(hostKey) || trimmedQuery.isNotEmpty()
                    val allSessions = client.lists.values.flatten()
                        .distinctBy { it.id }
                        .filter { !it.archived && (trimmedQuery.isEmpty() || it.title.contains(trimmedQuery, ignoreCase = true)) }
                        .sortedWith(compareByDescending<SessionSummary> { it.pinned }.thenByDescending { it.updatedMs ?: it.createdMs ?: 0L })
                    val labelLower = record.host.label.lowercase()
                    val isDesktopHost = labelLower.contains("(desktop)") || labelLower.contains("（desktop）") ||
                        (client.ready && !allSessions.any { it.isTerminal } && client.projects.none { it["id"]?.string == "mtty" })
                    val openTerminals = if (isDesktopHost) {
                        allSessions.filter { !it.isTerminal }
                    } else {
                        allSessions.filter { it.isTerminal || it.active }
                    }
                    val isMttyHost = !isDesktopHost && (
                        allSessions.any { it.isTerminal } ||
                            client.projects.any { it["id"]?.string == "mtty" }
                        )
                    val hostDisplayLabel = record.host.label.let { raw ->
                        val lower = raw.lowercase()
                        if (isMttyHost && !lower.contains("(mtty)") && !lower.contains("（mtty）") && !lower.contains("(desktop)") && !lower.contains("（desktop）")) {
                            "$raw (mtty)"
                        } else {
                            raw
                        }
                    }
                    val isOfflineAccountHost = record.accountID != null && !client.ready

                    item(hostKey) {
                        Row(
                            modifier = Modifier
                                .fillMaxWidth()
                                .clip(RoundedCornerShape(10.dp))
                                .clickable { toggleCollapse(hostKey) }
                                .padding(horizontal = 10.dp, vertical = 8.dp),
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(6.dp),
                        ) {
                            Icon(
                                if (hostExpanded) Icons.Rounded.ExpandMore else Icons.Rounded.ChevronRight,
                                contentDescription = null,
                                tint = palette.secondaryText,
                                modifier = Modifier.size(16.dp),
                            )
                            Box(
                                Modifier
                                    .size(8.dp)
                                    .background(if (client.ready) MiaoGreen else MiaoOrange, CircleShape),
                            )
                            Text(
                                text = hostDisplayLabel,
                                fontSize = 14.sp,
                                fontWeight = FontWeight.SemiBold,
                                color = palette.primaryText,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                                modifier = Modifier.weight(1f),
                            )
                            Text("${openTerminals.size}", fontSize = 11.5.sp, color = palette.tertiaryText)
                            if (isOfflineAccountHost) {
                                Box(
                                    contentAlignment = Alignment.Center,
                                    modifier = Modifier
                                        .size(26.dp)
                                        .clip(CircleShape)
                                        .clickable { onRequestDeleteHost(record.host.target.hostID, record.host.label) },
                                ) {
                                    Icon(Icons.Rounded.Delete, contentDescription = "删除离线电脑", tint = MiaoRed, modifier = Modifier.size(16.dp))
                                }
                            } else {
                                Box(
                                    contentAlignment = Alignment.Center,
                                    modifier = Modifier
                                        .size(26.dp)
                                        .clip(CircleShape)
                                        .clickable { onNewRemoteTerminal(client) },
                                ) {
                                    Icon(Icons.Rounded.Add, contentDescription = "新建终端", tint = palette.accent, modifier = Modifier.size(18.dp))
                                }
                            }
                        }
                    }

                    if (hostExpanded) {
                        if (openTerminals.isNotEmpty()) {
                            item("$hostKey:open-hdr") {
                                Text(
                                    if (isDesktopHost) "桌面会话 (${openTerminals.size})" else "打开中的终端 (${openTerminals.size})",
                                    fontSize = 11.5.sp,
                                    fontWeight = FontWeight.Medium,
                                    color = palette.tertiaryText,
                                    modifier = Modifier.padding(start = 26.dp, top = 4.dp, bottom = 2.dp),
                                )
                            }
                            items(openTerminals, key = { "${record.id}:open:${it.id}" }) { s ->
                                RemoteDrawerRow(
                                    summary = s,
                                    selected = activeSessionID == s.id,
                                    isOpen = true,
                                    onClick = { onSelectRemote(client, s) },
                                    onClose = { onRequestCloseRemote(client, s) },
                                )
                            }
                        } else if (isDesktopHost && client.ready) {
                            item("$hostKey:desktop-empty") {
                                Text(
                                    "暂无桌面会话，点右上角 + 可新建",
                                    fontSize = 11.5.sp,
                                    color = palette.tertiaryText,
                                    modifier = Modifier.padding(start = 26.dp, top = 4.dp, bottom = 6.dp, end = 12.dp),
                                )
                            }
                        }
                        if (!isDesktopHost) {
                            item("$hostKey:resume-hint") {
                                Text(
                                    "在终端输入 /resume 可恢复历史会话",
                                    fontSize = 11.5.sp,
                                    color = palette.tertiaryText,
                                    modifier = Modifier.padding(start = 26.dp, top = 4.dp, bottom = 6.dp, end = 12.dp),
                                )
                            }
                        }
                    }
                }
            }

            // Local Sessions Section (Groups + Ungrouped)
            if (remoteVisible && filteredLocal.isNotEmpty()) {
                item("local-hdr") {
                    Text(
                        "本机",
                        fontSize = 12.sp,
                        fontWeight = FontWeight.SemiBold,
                        color = palette.secondaryText,
                        modifier = Modifier.padding(horizontal = 10.dp, vertical = 8.dp),
                    )
                }
            }

            for (group in agent.groups) {
                val itemsInGroup = filteredLocal.filter { it.groupID == group.id }
                val gKey = "group:${group.id}"
                val expanded = !collapsedKeys.contains(gKey) || trimmedQuery.isNotEmpty()
                if (trimmedQuery.isEmpty() || itemsInGroup.isNotEmpty() || group.name.contains(trimmedQuery, ignoreCase = true)) {
                    item(gKey) {
                        LocalGroupHeaderRow(
                            group = group,
                            count = itemsInGroup.size,
                            expanded = expanded,
                            onToggle = { toggleCollapse(gKey) },
                            onDelete = { agent.deleteGroup(group.id) },
                        )
                    }
                    if (expanded) {
                        items(itemsInGroup, key = { "local:${it.id}" }) { s ->
                            LocalDrawerRow(
                                session = s,
                                selected = activeSessionID == null && agent.currentID == s.id,
                                busy = agent.isSessionBusy(s.id),
                                indented = true,
                                onClick = { onSelectLocal(s.id) },
                                onArchive = { agent.archiveSession(s.id) },
                                onDelete = { agent.deleteSession(s.id) },
                            )
                        }
                    }
                }
            }

            val ungrouped = filteredLocal.filter { it.groupID == null }
            if (agent.groups.isNotEmpty() && ungrouped.isNotEmpty()) {
                item("ungrouped-hdr") {
                    Text(
                        "未分组",
                        fontSize = 11.5.sp,
                        fontWeight = FontWeight.SemiBold,
                        color = palette.tertiaryText,
                        modifier = Modifier.padding(horizontal = 12.dp, vertical = 6.dp),
                    )
                }
            }
            items(ungrouped, key = { "local:${it.id}" }) { s ->
                LocalDrawerRow(
                    session = s,
                    selected = activeSessionID == null && agent.currentID == s.id,
                    busy = agent.isSessionBusy(s.id),
                    indented = false,
                    onClick = { onSelectLocal(s.id) },
                    onArchive = { agent.archiveSession(s.id) },
                    onDelete = { agent.deleteSession(s.id) },
                )
            }
        }

        // Bottom Pinned Remote Control Footer (matching iOS bottom toggle!)
        HorizontalDivider(color = palette.hairline, modifier = Modifier.padding(horizontal = 16.dp))
        Column(
            modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 12.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                Icon(
                    Icons.Rounded.DesktopWindows,
                    contentDescription = null,
                    tint = if (remoteVisible) palette.accent else palette.secondaryText,
                    modifier = Modifier.size(20.dp),
                )
                Column(Modifier.weight(1f).clickable(onClick = onOpenAccount), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                    Text("远程控制", fontSize = 14.5.sp, fontWeight = FontWeight.SemiBold, color = palette.primaryText)
                    when {
                        model.accountBusy -> Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                            CircularProgressIndicator(strokeWidth = 2.dp, modifier = Modifier.size(11.dp), color = palette.accent)
                            Text("正在连接 GitHub / mhub…", fontSize = 11.5.sp, color = palette.secondaryText)
                        }
                        model.accountError != null -> Text(model.accountError!!, fontSize = 11.5.sp, color = MiaoRed, maxLines = 1, overflow = TextOverflow.Ellipsis)
                        remoteVisible -> Text(
                            "已连接 ${model.hosts.size} 台电脑 · mhub",
                            fontSize = 11.5.sp,
                            color = palette.secondaryText,
                        )
                        ThemePrefs.remoteEnabled -> Text(
                            "等待 GitHub 登录 · 点击管理账号",
                            fontSize = 11.5.sp,
                            color = palette.secondaryText,
                        )
                        else -> Text("开启后通过 GitHub 登录默认 mhub 自动连接", fontSize = 11.5.sp, color = palette.secondaryText)
                    }
                }
                Switch(
                    checked = ThemePrefs.remoteEnabled,
                    onCheckedChange = onToggleRemote,
                    colors = SwitchDefaults.colors(
                        checkedThumbColor = Color.White,
                        checkedTrackColor = MiaoGreen,
                    ),
                )
            }
        }
    }

    if (creatingGroup) {
        AlertDialog(
            onDismissRequest = { creatingGroup = false },
            title = { Text("新建本机分组") },
            text = {
                OutlinedTextField(
                    value = newGroupName,
                    onValueChange = { newGroupName = it },
                    placeholder = { Text("例如：工作 / 学习") },
                    singleLine = true,
                )
            },
            confirmButton = {
                BlueDoneButton("创建") {
                    if (newGroupName.isNotBlank()) agent.createGroup(newGroupName.trim())
                    creatingGroup = false
                }
            },
            dismissButton = { TextButton(onClick = { creatingGroup = false }) { Text("取消") } },
        )
    }
}

@Composable
private fun DrawerActionRow(label: String, icon: ImageVector, onClick: () -> Unit) {
    val palette = LocalMiaoPalette.current
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(10.dp))
            .clickable(onClick = onClick)
            .padding(horizontal = 12.dp, vertical = 10.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Icon(icon, contentDescription = null, tint = palette.primaryText.copy(alpha = 0.8f), modifier = Modifier.size(20.dp))
        Text(label, fontSize = 15.sp, fontWeight = FontWeight.Medium, color = palette.primaryText)
    }
}

@Composable
private fun RemoteDrawerRow(
    summary: SessionSummary,
    selected: Boolean,
    isOpen: Boolean,
    onClick: () -> Unit,
    onClose: () -> Unit,
) {
    val palette = LocalMiaoPalette.current
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .padding(start = 18.dp)
            .clip(RoundedCornerShape(10.dp))
            .background(if (selected) palette.accent.copy(alpha = 0.14f) else Color.Transparent)
            .clickable(onClick = onClick)
            .padding(horizontal = 10.dp, vertical = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Icon(
            imageVector = Icons.Rounded.Terminal,
            contentDescription = null,
            tint = if (selected) palette.accent else if (isOpen) MiaoGreen else palette.secondaryText,
            modifier = Modifier.size(16.dp),
        )
        Text(
            text = summary.title.ifBlank { summary.id },
            fontSize = 14.sp,
            fontWeight = if (selected) FontWeight.SemiBold else FontWeight.Normal,
            color = if (selected) palette.accent else palette.primaryText,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
            modifier = Modifier.weight(1f),
        )
        if (isOpen) {
            Box(
                contentAlignment = Alignment.Center,
                modifier = Modifier.size(24.dp).clip(CircleShape).clickable(onClick = onClose),
            ) {
                Icon(Icons.Rounded.Close, contentDescription = "关闭终端页", tint = palette.tertiaryText, modifier = Modifier.size(15.dp))
            }
        }
    }
}

@Composable
private fun LocalGroupHeaderRow(
    group: LocalSessionGroup,
    count: Int,
    expanded: Boolean,
    onToggle: () -> Unit,
    onDelete: () -> Unit,
) {
    val palette = LocalMiaoPalette.current
    var showMenu by remember { mutableStateOf(false) }
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(10.dp))
            .clickable(onClick = onToggle)
            .padding(horizontal = 10.dp, vertical = 7.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        Icon(if (expanded) Icons.Rounded.ExpandMore else Icons.Rounded.ChevronRight, contentDescription = null, tint = palette.secondaryText, modifier = Modifier.size(16.dp))
        Icon(Icons.Rounded.Folder, contentDescription = null, tint = palette.accent, modifier = Modifier.size(16.dp))
        Text(group.name, fontSize = 14.sp, fontWeight = FontWeight.Medium, color = palette.primaryText, modifier = Modifier.weight(1f), maxLines = 1, overflow = TextOverflow.Ellipsis)
        Text("$count", fontSize = 11.5.sp, color = palette.tertiaryText)
        Box {
            Icon(
                Icons.Rounded.MoreVert,
                contentDescription = "分组操作",
                tint = palette.tertiaryText,
                modifier = Modifier.size(16.dp).clickable { showMenu = true },
            )
            DropdownMenu(expanded = showMenu, onDismissRequest = { showMenu = false }) {
                DropdownMenuItem(text = { Text("删除分组", color = MiaoRed) }, onClick = { showMenu = false; onDelete() })
            }
        }
    }
}

@Composable
private fun LocalDrawerRow(
    session: LocalSession,
    selected: Boolean,
    busy: Boolean,
    indented: Boolean,
    onClick: () -> Unit,
    onArchive: () -> Unit,
    onDelete: () -> Unit,
) {
    val palette = LocalMiaoPalette.current
    var showMenu by remember { mutableStateOf(false) }
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .padding(start = if (indented) 18.dp else 0.dp)
            .clip(RoundedCornerShape(10.dp))
            .background(if (selected) palette.accent.copy(alpha = 0.14f) else Color.Transparent)
            .clickable(onClick = onClick)
            .padding(horizontal = 12.dp, vertical = 9.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Text(
            text = session.title.ifBlank { "新对话" },
            fontSize = 14.sp,
            fontWeight = if (selected) FontWeight.SemiBold else FontWeight.Normal,
            color = if (selected) palette.accent else palette.primaryText,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
            modifier = Modifier.weight(1f),
        )
        if (busy) {
            CircularProgressIndicator(
                strokeWidth = 2.dp,
                color = palette.accent,
                modifier = Modifier.size(13.dp),
            )
        }
        Box {
            Icon(
                Icons.Rounded.MoreVert,
                contentDescription = "会话操作",
                tint = palette.tertiaryText,
                modifier = Modifier.size(16.dp).clickable { showMenu = true },
            )
            DropdownMenu(expanded = showMenu, onDismissRequest = { showMenu = false }) {
                DropdownMenuItem(text = { Text("归档对话") }, onClick = { showMenu = false; onArchive() })
                DropdownMenuItem(text = { Text("删除对话", color = MiaoRed) }, onClick = { showMenu = false; onDelete() })
            }
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun AppearanceBottomSheet(onDismiss: () -> Unit) {
    val palette = LocalMiaoPalette.current
    val context = LocalContext.current
    val sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true)

    ModalBottomSheet(
        onDismissRequest = onDismiss,
        sheetState = sheetState,
        containerColor = palette.groupedBackground,
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .navigationBarsPadding()
                .padding(horizontal = 16.dp)
                .padding(bottom = 24.dp),
            verticalArrangement = Arrangement.spacedBy(14.dp),
        ) {
            Text("外观与字体", fontSize = 18.sp, fontWeight = FontWeight.SemiBold, color = palette.primaryText, modifier = Modifier.align(Alignment.CenterHorizontally))

            Surface(
                shape = RoundedCornerShape(18.dp),
                color = palette.cardBackground,
                border = BorderStroke(0.75.dp, palette.hairline),
                modifier = Modifier.fillMaxWidth(),
            ) {
                Column {
                    ConfigDropdownRow(
                        label = "外观模式",
                        currentText = ThemePrefs.appearance.labelZh,
                        options = AppearanceMode.entries.map { it.key to it.labelZh },
                        selectedKey = ThemePrefs.appearance.key,
                        onSelect = { ThemePrefs.setAppearance(context, AppearanceMode.fromKey(it)) },
                    )
                    HorizontalDivider(color = palette.hairline, modifier = Modifier.padding(horizontal = 16.dp))
                    val scaleOptions = listOf("-1" to "小", "0" to "标准", "1" to "大", "2" to "特大")
                    ConfigDropdownRow(
                        label = "字体大小",
                        currentText = scaleOptions.firstOrNull { it.first == ThemePrefs.fontScale.toString() }?.second ?: "标准",
                        options = scaleOptions,
                        selectedKey = ThemePrefs.fontScale.toString(),
                        onSelect = { ThemePrefs.setFontScale(context, it.toIntOrNull() ?: 0) },
                    )
                }
            }

            BlueDoneButton("完成", modifier = Modifier.fillMaxWidth().height(50.dp), onClick = onDismiss)
        }
    }
}

package dev.miao.app.ui

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.DrawerValue
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalDrawerSheet
import androidx.compose.material3.ModalNavigationDrawer
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.rememberDrawerState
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
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import dev.miao.app.AppModel
import dev.miao.app.HostClient
import dev.miao.app.KeepAlive
import dev.miao.app.SessionSummary
import dev.miao.app.local.LocalAgent
import dev.miao.core.RemotePermission
import kotlinx.coroutines.launch

/**
 * Unified ChatGPT-style root with slide-out navigation drawer (iOS #3490–#3498, #3578, #3590, #3599):
 * animated MiaoCatMark beside wordmark, Settings button in drawer header, persisted collapse states
 * for local groups and connected computers, remote folder picker for new mtty terminals, and full-screen Settings.
 */
@Composable
fun MiaoRoot(model: AppModel) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val agent = remember { LocalAgent(context, scope) }
    val drawerState = rememberDrawerState(DrawerValue.Closed)

    var showSettings by rememberSaveable { mutableStateOf(false) }
    var showAccount by rememberSaveable { mutableStateOf(false) }
    var showPairing by rememberSaveable { mutableStateOf(false) }
    var showKeepAlive by rememberSaveable { mutableStateOf(true) }
    var pairingLink by rememberSaveable { mutableStateOf("") }
    var providersHost by remember { mutableStateOf<HostClient?>(null) }
    var folderPickerHost by remember { mutableStateOf<HostClient?>(null) }
    var openSession by remember { mutableStateOf<Pair<HostClient, SessionSummary>?>(null) }
    var closeTarget by remember { mutableStateOf<Pair<HostClient, SessionSummary>?>(null) }

    LaunchedEffect(model.incomingPairLink) {
        val link = model.incomingPairLink ?: return@LaunchedEffect
        pairingLink = link
        showPairing = true
        model.incomingPairLink = null
    }

    if (showSettings) {
        SettingsScreen(
            model = model,
            agent = agent,
            onOpenAccount = { showAccount = true },
            onOpenPairing = { showPairing = true },
            onOpenProviders = { providersHost = it },
            onClose = { showSettings = false },
        )
    } else {
        ModalNavigationDrawer(
            drawerState = drawerState,
            drawerContent = {
                ModalDrawerSheet(modifier = Modifier.width(316.dp).fillMaxHeight()) {
                    SidebarContent(
                        model = model,
                        agent = agent,
                        activeSessionID = openSession?.second?.id,
                        onSelectLocal = { id ->
                            openSession = null
                            agent.selectSession(id)
                            scope.launch { drawerState.close() }
                        },
                        onNewLocal = {
                            openSession = null
                            agent.newSession()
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
                        onOpenSettings = {
                            scope.launch { drawerState.close() }
                            showSettings = true
                        },
                        onOpenAccount = {
                            scope.launch { drawerState.close() }
                            showAccount = true
                        },
                        onOpenPairing = {
                            scope.launch { drawerState.close() }
                            showPairing = true
                        },
                    )
                }
            },
        ) {
            Column(Modifier.fillMaxSize()) {
                val bannerActivity = context as? androidx.activity.ComponentActivity
                if (showKeepAlive && bannerActivity != null && KeepAlive.shouldRemind(context)) {
                    KeepAliveBanner(bannerActivity, onDismiss = { showKeepAlive = false })
                }
                Box(Modifier.weight(1f)) {
                    val active = openSession
                    if (active != null) {
                        val remote = remember(active.first, active.second.id) { active.first.session(active.second) }
                        SessionScreen(
                            remote = remote,
                            onBack = { scope.launch { drawerState.open() } },
                            onClosed = { openSession = null },
                        )
                    } else if (model.hosts.isNotEmpty() && agent.messages.isEmpty() && !agent.ready) {
                        RemoteHomeScreen(
                            model = model,
                            onOpenDrawer = { scope.launch { drawerState.open() } },
                            onOpenSettings = { showSettings = true },
                            onOpenSession = { client, summary -> openSession = client to summary },
                            onNewTerminal = { client -> folderPickerHost = client },
                            onCloseSession = { client, summary -> closeTarget = client to summary },
                            onOpenAccount = { showAccount = true },
                            onPair = { showPairing = true },
                        )
                    } else {
                        LocalScreen(
                            agent = agent,
                            onOpenDrawer = { scope.launch { drawerState.open() } },
                            onOpenSettings = { showSettings = true },
                        )
                    }
                }
            }
        }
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
                    colors = ButtonDefaults.buttonColors(containerColor = MaterialTheme.colorScheme.error),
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
}

@Composable
private fun SidebarContent(
    model: AppModel,
    agent: LocalAgent,
    activeSessionID: String?,
    onSelectLocal: (String) -> Unit,
    onNewLocal: () -> Unit,
    onSelectRemote: (HostClient, SessionSummary) -> Unit,
    onNewRemoteTerminal: (HostClient) -> Unit,
    onRequestCloseRemote: (HostClient, SessionSummary) -> Unit,
    onOpenSettings: () -> Unit,
    onOpenAccount: () -> Unit,
    onOpenPairing: () -> Unit,
) {
    Column(Modifier.fillMaxSize().padding(horizontal = 12.dp, vertical = 14.dp)) {
        // Drawer header with animated MiaoCatMark + wordmark + Settings button (#3493, #3599)
        Row(
            Modifier.fillMaxWidth().padding(bottom = 10.dp),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                MiaoCatMark(size = 30.dp)
                Text("miao", style = MaterialTheme.typography.titleMedium, fontWeight = FontWeight.Bold)
            }
            Row(horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                TextButton(onClick = onNewLocal) { Text("+ 新对话", fontSize = 12.sp) }
                TextButton(onClick = onOpenSettings) { Text("设置", fontSize = 12.sp) }
            }
        }
        HorizontalDivider()
        Spacer(Modifier.height(8.dp))

        LazyColumn(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(6.dp)) {
            // Connected Computers section
            item("computers-header") {
                Row(
                    Modifier.fillMaxWidth().padding(vertical = 4.dp),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text("远程电脑", style = MaterialTheme.typography.labelMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
                    Row {
                        TextButton(onClick = onOpenAccount) { Text(if (model.accountSignedIn) "刷新" else "登录", fontSize = 11.sp) }
                        TextButton(onClick = onOpenPairing) { Text("配对", fontSize = 11.sp) }
                    }
                }
            }

            if (model.hosts.isEmpty()) {
                item("no-hosts") {
                    Text(
                        "尚未连接电脑。登录 GitHub 账号或扫码配对即可远程控制 mtty 终端。",
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        modifier = Modifier.padding(horizontal = 6.dp, vertical = 4.dp),
                    )
                }
            } else {
                for (host in model.hosts) {
                    val client = model.hostClient(host.id)
                    val hostKey = host.host.target.hostID
                    val collapsed = model.collapsedComputers.contains(hostKey)
                    val allSessions = client?.lists?.values?.flatten().orEmpty()
                        .distinctBy { it.id }
                        .filterNot { it.archived }

                    item("host-$hostKey") {
                        Surface(
                            shape = RoundedCornerShape(10.dp),
                            color = MaterialTheme.colorScheme.surfaceVariant.copy(alpha = 0.45f),
                            modifier = Modifier.fillMaxWidth().clickable { model.toggleComputerCollapsed(hostKey) },
                        ) {
                            Row(
                                Modifier.padding(horizontal = 10.dp, vertical = 8.dp),
                                horizontalArrangement = Arrangement.SpaceBetween,
                                verticalAlignment = Alignment.CenterVertically,
                            ) {
                                Column(Modifier.weight(1f)) {
                                    Text(
                                        "${if (collapsed) "▸" else "▾"} ${host.host.label}",
                                        fontWeight = FontWeight.SemiBold,
                                        maxLines = 1,
                                        overflow = TextOverflow.Ellipsis,
                                    )
                                    Text(
                                        client?.connectionDescription() ?: "未连接",
                                        style = MaterialTheme.typography.labelSmall,
                                        color = if (client?.ready == true) MiaoBlue else MaterialTheme.colorScheme.onSurfaceVariant,
                                    )
                                }
                                if (client != null && client.ready && host.grant.permissions.contains(RemotePermission.SessionCreate)) {
                                    TextButton(onClick = { onNewRemoteTerminal(client) }) {
                                        Text("+ 终端", fontSize = 11.sp, color = MiaoBlue)
                                    }
                                }
                            }
                        }
                    }

                    if (!collapsed && client != null) {
                        items(allSessions, key = { "remote-${hostKey}-${it.id}" }) { summary ->
                            val selected = activeSessionID == summary.id
                            Surface(
                                shape = RoundedCornerShape(8.dp),
                                color = if (selected) MiaoBlue.copy(alpha = 0.14f) else MaterialTheme.colorScheme.surface,
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .padding(start = 10.dp)
                                    .clickable { onSelectRemote(client, summary) },
                            ) {
                                Row(
                                    Modifier.padding(horizontal = 10.dp, vertical = 8.dp),
                                    horizontalArrangement = Arrangement.SpaceBetween,
                                    verticalAlignment = Alignment.CenterVertically,
                                ) {
                                    Text(
                                        (if (summary.isTerminal) "⌘ " else "💬 ") + summary.title.ifBlank { summary.id },
                                        style = MaterialTheme.typography.bodySmall,
                                        fontWeight = if (selected) FontWeight.SemiBold else FontWeight.Normal,
                                        maxLines = 1,
                                        overflow = TextOverflow.Ellipsis,
                                        modifier = Modifier.weight(1f),
                                    )
                                    Text(
                                        "✕",
                                        style = MaterialTheme.typography.labelSmall,
                                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                                        modifier = Modifier.clickable { onRequestCloseRemote(client, summary) }.padding(start = 8.dp),
                                    )
                                }
                            }
                        }
                    }
                }
            }

            item("local-divider") {
                Spacer(Modifier.height(6.dp))
                HorizontalDivider()
                Spacer(Modifier.height(6.dp))
                Text("本地对话", style = MaterialTheme.typography.labelMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
            }

            items(agent.sessions, key = { "local-${it.id}" }) { s ->
                val selected = activeSessionID == null && agent.currentID == s.id
                Surface(
                    shape = RoundedCornerShape(8.dp),
                    color = if (selected) MiaoBlue.copy(alpha = 0.14f) else MaterialTheme.colorScheme.surface,
                    modifier = Modifier.fillMaxWidth().clickable { onSelectLocal(s.id) },
                ) {
                    Row(
                        Modifier.padding(horizontal = 10.dp, vertical = 8.dp),
                        horizontalArrangement = Arrangement.SpaceBetween,
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Text(
                            s.title.ifBlank { "新对话" },
                            style = MaterialTheme.typography.bodySmall,
                            fontWeight = if (selected) FontWeight.SemiBold else FontWeight.Normal,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                            modifier = Modifier.weight(1f),
                        )
                        if (agent.sessions.size > 1) {
                            Text(
                                "✕",
                                style = MaterialTheme.typography.labelSmall,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                                modifier = Modifier.clickable { agent.deleteSession(s.id) }.padding(start = 8.dp),
                            )
                        }
                    }
                }
            }
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun RemoteHomeScreen(
    model: AppModel,
    onOpenDrawer: () -> Unit,
    onOpenSettings: () -> Unit,
    onOpenSession: (HostClient, SessionSummary) -> Unit,
    onNewTerminal: (HostClient) -> Unit,
    onCloseSession: (HostClient, SessionSummary) -> Unit,
    onOpenAccount: () -> Unit,
    onPair: () -> Unit,
) {
    Scaffold(
        topBar = {
            TopAppBar(
                navigationIcon = { TextButton(onClick = onOpenDrawer) { Text("☰") } },
                title = {
                    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        MiaoCatMark(size = 26.dp)
                        Text("远程控制", fontWeight = FontWeight.SemiBold)
                    }
                },
                actions = {
                    TextButton(onClick = { model.refreshDirectory() }) { Text("刷新") }
                    TextButton(onClick = onOpenSettings) { Text("设置") }
                },
            )
        },
    ) { padding ->
        LazyColumn(
            Modifier.fillMaxSize().padding(padding).padding(horizontal = 14.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            if (model.hosts.isEmpty()) {
                item("empty") {
                    Column(
                        Modifier.fillMaxWidth().padding(vertical = 48.dp),
                        horizontalAlignment = Alignment.CenterHorizontally,
                        verticalArrangement = Arrangement.spacedBy(12.dp),
                    ) {
                        MiaoCatMark(size = 56.dp)
                        Text("还没有连接的电脑", style = MaterialTheme.typography.titleMedium, fontWeight = FontWeight.SemiBold)
                        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                            BlueDoneButton("登录中继账户", onClick = onOpenAccount)
                            OutlinedButton(onClick = onPair) { Text("扫码配对") }
                        }
                    }
                }
            }
            items(model.hosts, key = { it.id }) { host ->
                val client = model.hostClient(host.id) ?: return@items
                val sessions = client.lists.values.flatten().distinctBy { it.id }.filterNot { it.archived }
                Surface(shape = RoundedCornerShape(14.dp), tonalElevation = 1.dp, modifier = Modifier.fillMaxWidth()) {
                    Column(Modifier.padding(14.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                        Row(
                            Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.SpaceBetween,
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Column(Modifier.weight(1f)) {
                                Text(host.host.label, style = MaterialTheme.typography.titleSmall, fontWeight = FontWeight.SemiBold)
                                Text(client.connectionDescription(), style = MaterialTheme.typography.bodySmall, color = if (client.ready) MiaoBlue else MaterialTheme.colorScheme.onSurfaceVariant)
                            }
                            if (client.ready && host.grant.permissions.contains(RemotePermission.SessionCreate)) {
                                BlueDoneButton("+ 新建终端") { onNewTerminal(client) }
                            }
                        }
                        for (s in sessions.take(8)) {
                            Surface(
                                shape = RoundedCornerShape(8.dp),
                                color = MaterialTheme.colorScheme.surfaceVariant.copy(alpha = 0.4f),
                                modifier = Modifier.fillMaxWidth().clickable { onOpenSession(client, s) },
                            ) {
                                Row(
                                    Modifier.padding(horizontal = 10.dp, vertical = 9.dp),
                                    horizontalArrangement = Arrangement.SpaceBetween,
                                    verticalAlignment = Alignment.CenterVertically,
                                ) {
                                    Text(
                                        (if (s.isTerminal) "⌘ " else "💬 ") + s.title.ifBlank { s.id },
                                        style = MaterialTheme.typography.bodyMedium,
                                        maxLines = 1,
                                        overflow = TextOverflow.Ellipsis,
                                        modifier = Modifier.weight(1f),
                                    )
                                    TextButton(onClick = { onCloseSession(client, s) }) {
                                        Text(if (s.isTerminal) "关闭" else "删除", fontSize = 11.sp, color = MaterialTheme.colorScheme.error)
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

package dev.miao.app.ui

import androidx.compose.foundation.BorderStroke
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
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.ArrowBack
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material.icons.rounded.Folder
import androidx.compose.material.icons.rounded.Search
import androidx.compose.material.icons.rounded.Terminal
import androidx.compose.material.icons.rounded.Visibility
import androidx.compose.material.icons.rounded.VisibilityOff
import androidx.compose.material3.CircularProgressIndicator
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
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import dev.miao.app.BrowseEntry
import dev.miao.app.HostClient
import kotlinx.coroutines.launch

@Composable
fun FolderPickerDialog(
    client: HostClient,
    onCreated: (String?) -> Unit,
    onDismiss: () -> Unit,
) {
    val palette = LocalMiaoPalette.current
    val scope = rememberCoroutineScope()
    var currentPath by remember { mutableStateOf("") }
    var currentName by remember { mutableStateOf(client.record.host.label) }
    var pathStack by remember { mutableStateOf<List<String>>(emptyList()) }
    val isRoot = currentPath.isEmpty()
    val parentPath = pathStack.lastOrNull().orEmpty()
    var entries by remember { mutableStateOf<List<BrowseEntry>>(emptyList()) }
    var loading by remember { mutableStateOf(true) }
    var creating by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    var searchQuery by rememberSaveable { mutableStateOf("") }
    var showHidden by rememberSaveable { mutableStateOf(false) }

    fun loadDir(path: String, pushHistory: Boolean = false) {
        if (pushHistory) pathStack = pathStack + currentPath
        loading = true
        error = null
        scope.launch {
            runCatching { client.listDirectory(path) }
                .onSuccess { (name, list) ->
                    currentPath = path
                    currentName = name.ifBlank { client.record.host.label }
                    entries = list
                }
                .onFailure {
                    error = "无法读取目录（请确认主机在线且支持目录浏览）"
                }
            loading = false
        }
    }

    LaunchedEffect(client) { loadDir("") }

    val filtered = remember(entries, searchQuery, showHidden) {
        val q = searchQuery.trim()
        entries.filter { entry ->
            val hiddenOk = showHidden || !entry.name.startsWith(".")
            val matchOk = q.isEmpty() || entry.name.contains(q, ignoreCase = true)
            hiddenOk && matchOk
        }
    }

    Dialog(
        onDismissRequest = onDismiss,
        properties = DialogProperties(usePlatformDefaultWidth = false),
    ) {
        Surface(color = palette.canvas, modifier = Modifier.fillMaxSize()) {
            Column(Modifier.fillMaxSize().statusBarsPadding().navigationBarsPadding()) {
                // Top bar
                Row(
                    modifier = Modifier.fillMaxWidth().padding(horizontal = 8.dp, vertical = 8.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    if (!isRoot) {
                        IconButton(onClick = { val prev = parentPath; pathStack = pathStack.dropLast(1); loadDir(prev, pushHistory = false) }) {
                            Icon(Icons.AutoMirrored.Rounded.ArrowBack, contentDescription = "上一级", tint = palette.accent)
                        }
                    } else {
                        IconButton(onClick = onDismiss) {
                            Icon(Icons.Rounded.Close, contentDescription = "关闭", tint = palette.secondaryText)
                        }
                    }
                    Column(Modifier.weight(1f)) {
                        Text(
                            text = currentName,
                            fontSize = 17.sp,
                            fontWeight = FontWeight.SemiBold,
                            color = palette.primaryText,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                        Text(
                            text = if (isRoot) {
                                val lower = client.record.host.label.lowercase()
                                if (lower.contains("(desktop)") || lower.contains("（desktop）")) "选择桌面会话的工作目录"
                                else "选择打开 mtty 终端的目录"
                            } else currentPath,
                            fontSize = 11.5.sp,
                            fontFamily = FontFamily.Monospace,
                            color = palette.secondaryText,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                    }
                    IconButton(onClick = { showHidden = !showHidden }) {
                        Icon(
                            if (showHidden) Icons.Rounded.Visibility else Icons.Rounded.VisibilityOff,
                            contentDescription = "显示隐藏文件夹",
                            tint = if (showHidden) palette.accent else palette.secondaryText,
                        )
                    }
                    if (!isRoot) {
                        IconButton(onClick = onDismiss) {
                            Icon(Icons.Rounded.Close, contentDescription = "关闭", tint = palette.secondaryText)
                        }
                    }
                }

                // Search bar
                Surface(
                    shape = RoundedCornerShape(12.dp),
                    color = palette.subtleFill,
                    modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 4.dp),
                ) {
                    Row(
                        modifier = Modifier.padding(horizontal = 12.dp, vertical = 9.dp),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        Icon(Icons.Rounded.Search, contentDescription = null, tint = palette.secondaryText, modifier = Modifier.size(18.dp))
                        Box(Modifier.weight(1f)) {
                            if (searchQuery.isEmpty()) Text("筛选文件夹…", fontSize = 14.sp, color = palette.tertiaryText)
                            BasicTextField(
                                value = searchQuery,
                                onValueChange = { searchQuery = it },
                                singleLine = true,
                                textStyle = TextStyle(color = palette.primaryText, fontSize = 14.sp),
                                cursorBrush = SolidColor(palette.accent),
                                modifier = Modifier.fillMaxWidth(),
                            )
                        }
                        if (searchQuery.isNotEmpty()) {
                            Icon(
                                Icons.Rounded.Close,
                                contentDescription = "清空",
                                tint = palette.secondaryText,
                                modifier = Modifier.size(16.dp).clickable { searchQuery = "" },
                            )
                        }
                    }
                }

                HorizontalDivider(color = palette.hairline, modifier = Modifier.padding(top = 8.dp))

                // 3-Column Files-style Folder Grid matching iOS CreateSessionView!
                Box(Modifier.weight(1f).fillMaxWidth()) {
                    when {
                        loading -> Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
                            CircularProgressIndicator(color = palette.accent)
                        }
                        error != null -> Box(Modifier.fillMaxSize().padding(24.dp), contentAlignment = Alignment.Center) {
                            Text(error!!, color = MiaoRed, fontSize = 14.sp, textAlign = TextAlign.Center)
                        }
                        filtered.isEmpty() -> Box(Modifier.fillMaxSize().padding(24.dp), contentAlignment = Alignment.Center) {
                            Text("此目录下没有子文件夹，可直接点击下方按钮在此新建终端。", color = palette.secondaryText, fontSize = 14.sp, textAlign = TextAlign.Center)
                        }
                        else -> LazyVerticalGrid(
                            columns = GridCells.Fixed(3),
                            contentPadding = PaddingValues(14.dp),
                            horizontalArrangement = Arrangement.spacedBy(10.dp),
                            verticalArrangement = Arrangement.spacedBy(12.dp),
                            modifier = Modifier.fillMaxSize(),
                        ) {
                            items(filtered, key = { it.path }) { entry ->
                                Surface(
                                    shape = RoundedCornerShape(16.dp),
                                    color = palette.cardBackground,
                                    border = BorderStroke(0.75.dp, palette.hairline),
                                    modifier = Modifier
                                        .fillMaxWidth()
                                        .clip(RoundedCornerShape(16.dp))
                                        .clickable {
                                            searchQuery = ""
                                            loadDir(entry.path, pushHistory = true)
                                        },
                                ) {
                                    Column(
                                        modifier = Modifier.padding(horizontal = 8.dp, vertical = 12.dp),
                                        horizontalAlignment = Alignment.CenterHorizontally,
                                        verticalArrangement = Arrangement.spacedBy(6.dp),
                                    ) {
                                        Icon(
                                            Icons.Rounded.Folder,
                                            contentDescription = null,
                                            tint = if (entry.name.startsWith(".")) palette.accent.copy(alpha = 0.55f) else palette.accent,
                                            modifier = Modifier.size(44.dp),
                                        )
                                        Text(
                                            text = entry.name,
                                            fontSize = 13.sp,
                                            fontWeight = FontWeight.Medium,
                                            color = palette.primaryText,
                                            maxLines = 2,
                                            overflow = TextOverflow.Ellipsis,
                                            textAlign = TextAlign.Center,
                                        )
                                        entry.childCount?.let { cnt ->
                                            Text(
                                                text = "$cnt 项",
                                                fontSize = 11.sp,
                                                color = palette.tertiaryText,
                                            )
                                        }
                                    }
                                }
                            }
                        }
                    }
                }

                HorizontalDivider(color = palette.hairline)

                // Bottom action bar
                Column(
                    modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 12.dp),
                    verticalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                    BlueDoneButton(
                        label = if (creating) "正在电脑端打开 mtty 终端…" else if (isRoot) "在默认目录新建 mtty 终端" else "在此目录新建 mtty 终端",
                        enabled = !creating && !loading,
                        modifier = Modifier.fillMaxWidth().height(50.dp),
                    ) {
                        creating = true
                        error = null
                        scope.launch {
                            val createdID = runCatching { client.createTerminalOrSession(currentPath) }.getOrNull()
                            creating = false
                            if (createdID != null) {
                                onCreated(createdID)
                                onDismiss()
                            } else {
                                error = "新建终端失败，请确认电脑端 mtty 正在运行。"
                            }
                        }
                    }
                }
            }
        }
    }
}

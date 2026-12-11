package dev.miao.app.ui

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Checkbox
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import dev.miao.app.BrowseEntry
import dev.miao.app.HostClient
import kotlinx.coroutines.launch

/**
 * Remote directory browser backed by `fs.list` (iOS #3580, #3589, #3598, #3602).
 * Shows hidden folders with accurate subfolder counts, resets scroll position on navigation,
 * and opens a new desktop `mtty` terminal tab by default (falling back to a `miao` session if needed).
 */
@Composable
fun FolderPickerDialog(
    client: HostClient,
    onCreated: (String?) -> Unit,
    onDismiss: () -> Unit,
) {
    val scope = rememberCoroutineScope()
    val listState = rememberLazyListState()
    var pathStack by remember { mutableStateOf(listOf("")) }
    val currentPath = pathStack.last()
    var currentName by remember { mutableStateOf(client.record.host.label) }
    var entries by remember { mutableStateOf<List<BrowseEntry>>(emptyList()) }
    var showHidden by remember { mutableStateOf(true) }
    var loading by remember { mutableStateOf(true) }
    var creating by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }

    LaunchedEffect(currentPath) {
        loading = true
        error = null
        listState.scrollToItem(0)
        try {
            val (name, list) = client.listDirectory(currentPath)
            currentName = name
            entries = list
        } catch (failure: Throwable) {
            entries = emptyList()
            error = failure.message ?: "无法读取电脑目录"
        } finally {
            loading = false
        }
    }

    val visibleEntries = remember(entries, showHidden) {
        entries.filter { showHidden || !it.name.startsWith(".") }
    }

    AlertDialog(
        onDismissRequest = { if (!creating) onDismiss() },
        title = {
            Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                Text("选择电脑目录并新建终端", fontWeight = FontWeight.SemiBold)
                Text(
                    if (currentPath.isEmpty()) currentName else currentPath,
                    style = MaterialTheme.typography.bodySmall,
                    fontFamily = FontFamily.Monospace,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis,
                )
            }
        },
        text = {
            Column(Modifier.fillMaxWidth().heightIn(min = 240.dp, max = 420.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Row(
                    Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    if (pathStack.size > 1) {
                        OutlinedButton(onClick = { pathStack = pathStack.dropLast(1) }) {
                            Text("↑ 返回上级")
                        }
                    } else {
                        Spacer(Modifier.height(1.dp))
                    }
                    Row(
                        verticalAlignment = Alignment.CenterVertically,
                        modifier = Modifier.clickable { showHidden = !showHidden },
                    ) {
                        Checkbox(checked = showHidden, onCheckedChange = { showHidden = it })
                        Text("显示隐藏目录", style = MaterialTheme.typography.bodySmall)
                    }
                }

                error?.let {
                    Text(it, color = MaterialTheme.colorScheme.error, style = MaterialTheme.typography.bodySmall)
                }

                if (loading) {
                    Row(Modifier.fillMaxWidth().padding(24.dp), horizontalArrangement = Arrangement.Center) {
                        CircularProgressIndicator()
                    }
                } else if (visibleEntries.isEmpty()) {
                    Text(
                        "当前目录下没有子文件夹，可直接在此目录新建终端。",
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        modifier = Modifier.padding(vertical = 16.dp),
                    )
                } else {
                    LazyColumn(state = listState, verticalArrangement = Arrangement.spacedBy(4.dp)) {
                        items(visibleEntries, key = { it.path }) { entry ->
                            Surface(
                                shape = RoundedCornerShape(8.dp),
                                tonalElevation = 1.dp,
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .clickable { pathStack = pathStack + entry.path },
                            ) {
                                Row(
                                    Modifier.padding(horizontal = 12.dp, vertical = 10.dp),
                                    horizontalArrangement = Arrangement.SpaceBetween,
                                    verticalAlignment = Alignment.CenterVertically,
                                ) {
                                    Column(Modifier.weight(1f)) {
                                        Text(
                                            (if (entry.kind == "drive") "💽 " else "📁 ") + entry.name,
                                            style = MaterialTheme.typography.bodyMedium,
                                            maxLines = 1,
                                            overflow = TextOverflow.Ellipsis,
                                        )
                                        if (entry.childCount != null) {
                                            Text(
                                                "${entry.childCount} 个子项",
                                                style = MaterialTheme.typography.labelSmall,
                                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                                            )
                                        }
                                    }
                                    Text("›", color = MaterialTheme.colorScheme.onSurfaceVariant)
                                }
                            }
                        }
                    }
                }
            }
        },
        confirmButton = {
            BlueDoneButton(
                label = if (creating) "新建中…" else "在此目录新建终端",
                enabled = !creating && currentPath.isNotEmpty(),
            ) {
                creating = true
                error = null
                scope.launch {
                    try {
                        val id = client.createTerminalOrSession(currentPath)
                        onCreated(id)
                        onDismiss()
                    } catch (failure: Throwable) {
                        error = failure.message ?: "新建终端失败"
                    } finally {
                        creating = false
                    }
                }
            }
        },
        dismissButton = {
            TextButton(enabled = !creating, onClick = onDismiss) { Text("取消") }
        },
    )
}

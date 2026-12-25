package dev.miao.app.ui

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Check
import androidx.compose.material.icons.rounded.UnfoldMore
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import dev.miao.app.HostClient
import dev.miao.app.RemoteSession
import kotlinx.coroutines.launch

private fun variantDisplayName(raw: String): String = when (raw.lowercase()) {
    "low" -> "低 (low)"
    "medium" -> "中 (medium)"
    "high" -> "高 (high)"
    "xhigh" -> "极高 (xhigh)"
    "max" -> "最高 (max)"
    else -> raw
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun SessionSettingsDialog(
    remote: RemoteSession,
    client: HostClient,
    onDismiss: () -> Unit,
) {
    val palette = LocalMiaoPalette.current
    val scope = rememberCoroutineScope()
    val sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true)

    var loading by remember { mutableStateOf(remote.selection == null) }
    var saving by remember { mutableStateOf(false) }
    var errorMsg by remember { mutableStateOf<String?>(null) }

    val sel = remote.selection
    val providers = remember(sel) {
        sel?.models?.map { it.providerID }?.distinct()?.filter { it.isNotBlank() }.orEmpty()
    }

    var selectedProvider by remember(sel) {
        mutableStateOf(sel?.currentProviderID ?: providers.firstOrNull().orEmpty())
    }
    val modelsInProvider = remember(sel, selectedProvider) {
        if (selectedProvider.isBlank()) sel?.models.orEmpty()
        else sel?.models?.filter { it.providerID == selectedProvider }.orEmpty()
    }
    var selectedModelID by remember(sel, selectedProvider) {
        mutableStateOf(
            sel?.currentModelID?.takeIf { id -> modelsInProvider.any { it.modelID == id } }
                ?: modelsInProvider.firstOrNull()?.modelID.orEmpty(),
        )
    }
    val currentModelObj = remember(modelsInProvider, selectedModelID) {
        modelsInProvider.firstOrNull { it.modelID == selectedModelID }
    }
    var selectedVariant by remember(sel, selectedModelID) {
        mutableStateOf(
            sel?.currentVariant?.takeIf { v -> currentModelObj?.variants?.contains(v) == true }
                ?: currentModelObj?.variants?.firstOrNull().orEmpty(),
        )
    }
    val initialServerAgent = remember(sel) {
        sel?.currentAgent?.takeIf { id -> sel.agents.any { it.id == id } }.orEmpty()
    }
    var selectedAgent by remember(sel) {
        mutableStateOf(
            initialServerAgent.ifBlank {
                sel?.agents?.firstOrNull { it.id == "default" }?.id
                    ?: sel?.agents?.firstOrNull()?.id.orEmpty()
            },
        )
    }
    var agentTouched by remember(sel) { mutableStateOf(false) }

    LaunchedEffect(Unit) {
        loading = true
        remote.refreshSelection()
        loading = false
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
                text = "配置",
                fontSize = 18.sp,
                fontWeight = FontWeight.SemiBold,
                color = palette.primaryText,
                textAlign = TextAlign.Center,
                modifier = Modifier.fillMaxWidth(),
            )

            if (loading && sel == null) {
                Box(Modifier.fillMaxWidth().padding(vertical = 32.dp), contentAlignment = Alignment.Center) {
                    CircularProgressIndicator(color = palette.accent, modifier = Modifier.size(28.dp))
                }
            } else if (sel == null) {
                Surface(
                    shape = RoundedCornerShape(18.dp),
                    color = palette.cardBackground,
                    border = BorderStroke(0.75.dp, palette.hairline),
                    modifier = Modifier.fillMaxWidth(),
                ) {
                    Text(
                        "暂无法从 ${client.record.host.label} 获取配置项，请确认主机在线后重试。",
                        fontSize = 14.sp,
                        color = palette.secondaryText,
                        modifier = Modifier.padding(16.dp),
                    )
                }
            } else {
                // Grouped iOS-style configuration card
                Surface(
                    shape = RoundedCornerShape(18.dp),
                    color = palette.cardBackground,
                    border = BorderStroke(0.75.dp, palette.hairline),
                    modifier = Modifier.fillMaxWidth(),
                ) {
                    Column {
                        var hasRow = false
                        if (providers.size > 1) {
                            ConfigDropdownRow(
                                label = "服务商",
                                currentText = selectedProvider.ifBlank { "请选择" },
                                options = providers.map { it to it },
                                selectedKey = selectedProvider,
                                onSelect = { nextProvider ->
                                    selectedProvider = nextProvider
                                    val first = sel.models.firstOrNull { it.providerID == nextProvider }
                                    selectedModelID = first?.modelID.orEmpty()
                                    selectedVariant = first?.variants?.firstOrNull().orEmpty()
                                },
                            )
                            hasRow = true
                        }

                        if (modelsInProvider.isNotEmpty()) {
                            if (hasRow) HorizontalDivider(color = palette.hairline, modifier = Modifier.padding(horizontal = 16.dp))
                            ConfigDropdownRow(
                                label = "模型",
                                currentText = currentModelObj?.name ?: "请选择",
                                options = modelsInProvider.map { it.modelID to it.name },
                                selectedKey = selectedModelID,
                                onSelect = { nextModelID ->
                                    selectedModelID = nextModelID
                                    val m = modelsInProvider.firstOrNull { it.modelID == nextModelID }
                                    selectedVariant = m?.variants?.firstOrNull().orEmpty()
                                },
                            )
                            hasRow = true
                        }

                        val variants = currentModelObj?.variants.orEmpty()
                        if (variants.isNotEmpty()) {
                            if (hasRow) HorizontalDivider(color = palette.hairline, modifier = Modifier.padding(horizontal = 16.dp))
                            ConfigDropdownRow(
                                label = "推理强度",
                                currentText = if (selectedVariant.isBlank()) "默认" else variantDisplayName(selectedVariant),
                                options = variants.map { it to variantDisplayName(it) },
                                selectedKey = selectedVariant,
                                onSelect = { selectedVariant = it },
                            )
                            hasRow = true
                        }

                        if (sel.agents.isNotEmpty()) {
                            if (hasRow) HorizontalDivider(color = palette.hairline, modifier = Modifier.padding(horizontal = 16.dp))
                            ConfigDropdownRow(
                                label = sel.runtime?.modeLabel ?: "执行模式",
                                currentText = sel.agents.firstOrNull { it.id == selectedAgent }?.displayLabel ?: "请选择",
                                options = sel.agents.map { it.id to it.displayLabel },
                                selectedKey = selectedAgent,
                                onSelect = {
                                    selectedAgent = it
                                    agentTouched = true
                                },
                            )
                            hasRow = true
                        }

                        if (!hasRow) {
                            Text(
                                text = if (sel.effectiveRuntimeID == "terminal")
                                    "当前在 mtty 终端内。启动 agy / codex / claude / miao 后即可在此切换模型与执行模式。"
                                else "当前环境无可切换的模型或执行模式。",
                                fontSize = 14.sp,
                                color = palette.secondaryText,
                                modifier = Modifier.padding(16.dp),
                            )
                        }
                    }
                }

                // Mode description caption
                val modeDesc = sel.runtime?.modeDescription
                    ?: sel.agents.firstOrNull { it.id == selectedAgent }?.description
                if (!modeDesc.isNullOrBlank()) {
                    Text(
                        text = modeDesc,
                        fontSize = 12.sp,
                        lineHeight = 17.sp,
                        color = palette.secondaryText,
                        modifier = Modifier.padding(horizontal = 6.dp),
                    )
                }

                // Reset card matching iOS resetCard
                if (sel.models.isNotEmpty() || sel.agents.isNotEmpty()) {
                    Surface(
                        shape = RoundedCornerShape(18.dp),
                        color = palette.cardBackground,
                        border = BorderStroke(0.75.dp, palette.hairline),
                        modifier = Modifier
                            .fillMaxWidth()
                            .clip(RoundedCornerShape(18.dp))
                            .clickable {
                                selectedProvider = sel.currentProviderID ?: providers.firstOrNull().orEmpty()
                                selectedModelID = sel.currentModelID ?: sel.models.firstOrNull()?.modelID.orEmpty()
                                selectedVariant = sel.currentVariant.orEmpty()
                                selectedAgent = initialServerAgent.ifBlank {
                                    sel.agents.firstOrNull { it.id == "default" }?.id
                                        ?: sel.agents.firstOrNull()?.id.orEmpty()
                                }
                                agentTouched = false
                            },
                    ) {
                        Text(
                            text = "重置为默认设置",
                            fontSize = 15.5.sp,
                            color = palette.accent,
                            modifier = Modifier.padding(horizontal = 16.dp, vertical = 14.dp),
                        )
                    }
                }

                errorMsg?.let { err ->
                    Text(err, fontSize = 13.sp, color = MiaoRed, modifier = Modifier.padding(horizontal = 4.dp))
                }

                BlueDoneButton(
                    label = if (saving) "正在保存…" else "完成",
                    enabled = !saving,
                    modifier = Modifier.fillMaxWidth().height(50.dp),
                ) {
                    val modelChanged = selectedModelID.isNotBlank() &&
                        (selectedProvider != sel.currentProviderID.orEmpty() ||
                            selectedModelID != sel.currentModelID ||
                            selectedVariant != sel.currentVariant.orEmpty())
                    val agentChanged = selectedAgent.isNotBlank() &&
                        (selectedAgent != initialServerAgent) &&
                        (initialServerAgent.isNotBlank() || agentTouched)
                    if (!modelChanged && !agentChanged) {
                        onDismiss()
                        return@BlueDoneButton
                    }
                    saving = true
                    errorMsg = null
                    scope.launch {
                        var ok = true
                        if (modelChanged) {
                            val provider = currentModelObj?.providerID ?: selectedProvider
                            ok = remote.switchModel(provider, selectedModelID, selectedVariant.takeIf { it.isNotBlank() })
                        }
                        if (ok && agentChanged) {
                            ok = remote.switchAgent(selectedAgent)
                        }
                        saving = false
                        if (ok) onDismiss() else errorMsg = remote.error ?: "保存配置失败，请稍后重试。"
                    }
                }
            }
        }
    }
}

@Composable
internal fun ConfigDropdownRow(
    label: String,
    currentText: String,
    options: List<Pair<String, String>>,
    selectedKey: String,
    onSelect: (String) -> Unit,
    leadingIcon: androidx.compose.ui.graphics.vector.ImageVector? = null,
    badgeColor: androidx.compose.ui.graphics.Color? = null,
) {
    val palette = LocalMiaoPalette.current
    var expanded by remember { mutableStateOf(false) }

    Box(modifier = Modifier.fillMaxWidth()) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .clickable { expanded = true }
                .padding(horizontal = 16.dp, vertical = 13.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            if (leadingIcon != null && badgeColor != null) {
                androidx.compose.foundation.layout.Box(
                    contentAlignment = Alignment.Center,
                    modifier = Modifier
                        .size(28.dp)
                        .clip(RoundedCornerShape(7.dp))
                        .background(badgeColor),
                ) {
                    Icon(leadingIcon, contentDescription = null, tint = androidx.compose.ui.graphics.Color.White, modifier = Modifier.size(16.dp))
                }
            }
            Text(label, fontSize = 15.5.sp, color = palette.primaryText)
            Spacer(Modifier.weight(1f))
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                Text(
                    text = currentText,
                    fontSize = 15.sp,
                    color = palette.secondaryText,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                Icon(Icons.Rounded.UnfoldMore, contentDescription = null, tint = palette.secondaryText, modifier = Modifier.size(16.dp))
            }
        }

        DropdownMenu(expanded = expanded, onDismissRequest = { expanded = false }) {
            for ((key, title) in options) {
                DropdownMenuItem(
                    text = {
                        Text(
                            title,
                            fontWeight = if (key == selectedKey) FontWeight.SemiBold else FontWeight.Normal,
                            color = if (key == selectedKey) palette.accent else palette.primaryText,
                        )
                    },
                    trailingIcon = {
                        if (key == selectedKey) {
                            Icon(Icons.Rounded.Check, contentDescription = null, tint = palette.accent, modifier = Modifier.size(18.dp))
                        }
                    },
                    onClick = {
                        expanded = false
                        onSelect(key)
                    },
                )
            }
        }
    }
}

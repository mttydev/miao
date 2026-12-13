package dev.miao.app.ui

import android.content.Context
import android.content.Intent
import android.net.Uri
import androidx.browser.customtabs.CustomTabsIntent
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Check
import androidx.compose.material.icons.rounded.ContentCopy
import androidx.compose.material.icons.rounded.OpenInBrowser
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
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
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import dev.miao.app.local.LocalAgent
import dev.miao.app.local.LocalGoogleOAuthPrompt
import dev.miao.app.local.LocalOAuthClient
import dev.miao.app.local.LocalOAuthDevicePrompt
import dev.miao.app.local.LocalOAuthException
import dev.miao.app.local.LocalOAuthLoopbackServer
import dev.miao.app.local.LocalOAuthResult
import dev.miao.app.local.LocalPreset
import dev.miao.app.local.LocalProvider
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

internal fun openOAuthBrowser(context: Context, url: String) {
    val uri = Uri.parse(url)
    val launchedCustomTab = runCatching {
        val intent = CustomTabsIntent.Builder().setShowTitle(true).build()
        intent.intent.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        intent.launchUrl(context, uri)
        true
    }.getOrDefault(false)
    if (!launchedCustomTab) {
        runCatching {
            context.startActivity(Intent(Intent.ACTION_VIEW, uri).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
        }
    }
}

private fun upsertOAuthProvider(
    agent: LocalAgent,
    preset: LocalPreset,
    result: LocalOAuthResult,
) {
    val authKind = preset.oauthKind ?: return
    val existing = agent.providers.firstOrNull { it.authKind == authKind }
    val models = if (result.models.isNotEmpty()) result.models else preset.models
    val chosenModel = existing?.model?.takeIf { it.isNotBlank() && (models.isEmpty() || it in models) }
        ?: models.firstOrNull()
        ?: preset.defaultModel
    val mergedNames = (existing?.modelNames ?: emptyMap()) + result.modelNames
    val saved = (existing ?: LocalProvider()).copy(
        name = existing?.name?.takeIf { it.isNotBlank() } ?: preset.name,
        baseURL = preset.baseURL,
        apiKey = result.accessToken,
        model = chosenModel,
        authKind = authKind,
        oauthRefreshToken = result.refreshToken,
        oauthExpiresAt = result.expiresAt,
        oauthAccountID = result.accountID.ifBlank { existing?.oauthAccountID.orEmpty() },
        oauthProjectID = result.projectID.ifBlank { existing?.oauthProjectID.orEmpty() },
        availableModels = models,
        modelNames = mergedNames,
    )
    agent.save(saved)
    agent.select(saved.id)
}

@Composable
internal fun DeviceOAuthDialog(
    preset: LocalPreset,
    agent: LocalAgent,
    onDismiss: () -> Unit,
) {
    val palette = LocalMiaoPalette.current
    val context = LocalContext.current
    var prompt by remember { mutableStateOf<LocalOAuthDevicePrompt?>(null) }
    var statusText by remember { mutableStateOf("正在向服务商请求设备授权码…") }
    var errorText by remember { mutableStateOf<String?>(null) }
    var copied by remember { mutableStateOf(false) }

    LaunchedEffect(copied) {
        if (copied) {
            delay(1500)
            copied = false
        }
    }

    LaunchedEffect(preset.id) {
        val kind = preset.oauthKind ?: return@LaunchedEffect
        try {
            val started = LocalOAuthClient.startDeviceAuth(kind)
            prompt = started
            statusText = "等待在浏览器中完成授权…"
            val result = LocalOAuthClient.pollDeviceAuth(started)
            upsertOAuthProvider(agent, preset, result)
            onDismiss()
        } catch (err: Throwable) {
            errorText = (err as? LocalOAuthException)?.text ?: err.message ?: "授权失败，请重试"
        }
    }

    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(preset.name) },
        text = {
            Column(
                modifier = Modifier.fillMaxWidth(),
                horizontalAlignment = Alignment.CenterHorizontally,
                verticalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                val activePrompt = prompt
                if (errorText != null) {
                    Text(errorText.orEmpty(), color = MiaoRed, fontSize = 13.5.sp)
                } else if (activePrompt == null) {
                    CircularProgressIndicator(strokeWidth = 2.5.dp, color = palette.accent, modifier = Modifier.size(28.dp))
                    Text(statusText, color = palette.secondaryText, fontSize = 13.5.sp)
                } else {
                    Text(
                        "请复制下方一次性授权码，在浏览器中粘贴确认授权：",
                        color = palette.secondaryText,
                        fontSize = 13.sp,
                        textAlign = TextAlign.Center,
                    )
                    Surface(
                        shape = RoundedCornerShape(14.dp),
                        color = palette.subtleFill,
                        border = BorderStroke(0.75.dp, palette.hairline),
                        modifier = Modifier
                            .fillMaxWidth()
                            .clickable {
                                copyToClipboard(context, "oauth_code", activePrompt.userCode)
                                copied = true
                            },
                    ) {
                        Row(
                            modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 14.dp),
                            horizontalArrangement = Arrangement.Center,
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Text(
                                text = activePrompt.userCode,
                                fontFamily = FontFamily.Monospace,
                                fontSize = 22.sp,
                                fontWeight = FontWeight.Bold,
                                color = palette.primaryText,
                            )
                            Spacer(Modifier.size(10.dp))
                            Icon(
                                imageVector = if (copied) Icons.Rounded.Check else Icons.Rounded.ContentCopy,
                                contentDescription = "复制授权码",
                                tint = if (copied) MiaoGreen else palette.accent,
                                modifier = Modifier.size(18.dp),
                            )
                        }
                    }

                    BlueDoneButton(
                        label = "复制授权码并打开浏览器",
                        modifier = Modifier.fillMaxWidth().height(44.dp),
                    ) {
                        copyToClipboard(context, "oauth_code", activePrompt.userCode)
                        copied = true
                        openOAuthBrowser(context, activePrompt.verificationURL)
                    }

                    Row(
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        CircularProgressIndicator(strokeWidth = 2.dp, color = palette.accent, modifier = Modifier.size(15.dp))
                        Text(statusText, color = palette.secondaryText, fontSize = 12.5.sp)
                    }
                }
            }
        },
        confirmButton = {},
        dismissButton = {
            TextButton(onClick = onDismiss) { Text("取消") }
        },
    )
}

@Composable
internal fun GoogleOAuthDialog(
    preset: LocalPreset,
    agent: LocalAgent,
    onDismiss: () -> Unit,
) {
    val palette = LocalMiaoPalette.current
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val loopback = remember { LocalOAuthLoopbackServer() }

    var prompt by remember { mutableStateOf<LocalGoogleOAuthPrompt?>(null) }
    var loopbackActive by remember { mutableStateOf(false) }
    var busyText by remember { mutableStateOf<String?>("正在准备 Google 授权参数…") }
    var errorText by remember { mutableStateOf<String?>(null) }
    var manualUrl by remember { mutableStateOf("") }
    var showManual by remember { mutableStateOf(false) }

    fun finishWithCallback(activePrompt: LocalGoogleOAuthPrompt, callbackUrl: String) {
        scope.launch {
            busyText = "已收到授权回调，正在换取令牌并发现可用模型…"
            errorText = null
            try {
                val result = LocalOAuthClient.completeGoogleOAuth(activePrompt, callbackUrl)
                upsertOAuthProvider(agent, preset, result)
                onDismiss()
            } catch (err: Throwable) {
                busyText = null
                errorText = (err as? LocalOAuthException)?.text ?: err.message ?: "Google 授权失败"
            }
        }
    }

    LaunchedEffect(preset.id) {
        try {
            val started = LocalOAuthClient.startGoogleOAuth()
            prompt = started
            val startedServer = loopback.start(port = 51121, callbackPath = "/oauth-callback") { callbackUrl ->
                finishWithCallback(started, callbackUrl)
            }
            loopbackActive = startedServer
            if (!startedServer) showManual = true
            busyText = null
        } catch (err: Throwable) {
            busyText = null
            errorText = (err as? LocalOAuthException)?.text ?: err.message ?: "无法初始化 Google OAuth"
        }
    }

    DisposableEffect(Unit) {
        onDispose { loopback.stop() }
    }

    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(preset.name) },
        text = {
            Column(
                modifier = Modifier.fillMaxWidth(),
                verticalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                if (busyText != null) {
                    Row(
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(10.dp),
                    ) {
                        CircularProgressIndicator(strokeWidth = 2.dp, color = palette.accent, modifier = Modifier.size(18.dp))
                        Text(busyText.orEmpty(), fontSize = 13.5.sp, color = palette.secondaryText)
                    }
                } else {
                    val activePrompt = prompt
                    if (activePrompt != null) {
                        Text(
                            text = if (loopbackActive) {
                                "已启动本地自动回调监听（localhost:51121）。点击下方按钮在浏览器完成 Google 登录，授权后将自动回传完成配置。"
                            } else {
                                "点击下方按钮在浏览器完成 Google 登录，跳转后复制地址栏中的 localhost 链接粘贴到下方。"
                            },
                            fontSize = 13.sp,
                            color = palette.secondaryText,
                        )
                        BlueDoneButton(
                            label = "打开浏览器登录 Google",
                            modifier = Modifier.fillMaxWidth().height(44.dp),
                        ) {
                            openOAuthBrowser(context, activePrompt.authorizeURL)
                        }
                        if (!showManual) {
                            TextButton(
                                onClick = { showManual = true },
                                modifier = Modifier.align(Alignment.End),
                            ) {
                                Text("自动回调未触发？手动粘贴链接", fontSize = 12.sp)
                            }
                        } else {
                            OutlinedTextField(
                                value = manualUrl,
                                onValueChange = { manualUrl = it },
                                label = { Text("回调链接 (http://localhost:51121/...)") },
                                singleLine = true,
                                modifier = Modifier.fillMaxWidth(),
                            )
                            OutlinedButton(
                                onClick = { finishWithCallback(activePrompt, manualUrl) },
                                enabled = manualUrl.trim().isNotEmpty(),
                                modifier = Modifier.fillMaxWidth(),
                            ) {
                                Text("提交回调链接")
                            }
                        }
                    }
                }
                errorText?.let { err ->
                    Text(err, color = MiaoRed, fontSize = 13.sp)
                }
            }
        },
        confirmButton = {},
        dismissButton = {
            TextButton(onClick = onDismiss) { Text("取消") }
        },
    )
}

@Composable
internal fun CommandCodeOAuthDialog(
    preset: LocalPreset,
    agent: LocalAgent,
    onDismiss: () -> Unit,
) {
    val palette = LocalMiaoPalette.current
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    var keyDraft by remember { mutableStateOf("") }
    var busy by remember { mutableStateOf(false) }
    var errorText by remember { mutableStateOf<String?>(null) }

    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(preset.name) },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                Text(
                    "打开 Command Code 授权页面登录并复制 CLI 授权密钥，粘贴到下方即可自动拉取可用模型。",
                    fontSize = 13.sp,
                    color = palette.secondaryText,
                )
                OutlinedButton(
                    onClick = { openOAuthBrowser(context, LocalOAuthClient.COMMAND_CODE_STUDIO_AUTH_URL) },
                    modifier = Modifier.fillMaxWidth(),
                ) {
                    Icon(Icons.Rounded.OpenInBrowser, contentDescription = null, modifier = Modifier.size(16.dp))
                    Spacer(Modifier.size(6.dp))
                    Text("打开 Command Code 授权页")
                }
                OutlinedTextField(
                    value = keyDraft,
                    onValueChange = { keyDraft = it },
                    label = { Text("授权密钥") },
                    singleLine = true,
                    modifier = Modifier.fillMaxWidth(),
                )
                if (busy) {
                    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        CircularProgressIndicator(strokeWidth = 2.dp, color = palette.accent, modifier = Modifier.size(16.dp))
                        Text("正在验证并拉取模型…", fontSize = 12.5.sp, color = palette.secondaryText)
                    }
                }
                errorText?.let { Text(it, color = MiaoRed, fontSize = 13.sp) }
            }
        },
        confirmButton = {
            BlueDoneButton("验证并保存") {
                if (busy) return@BlueDoneButton
                busy = true
                errorText = null
                scope.launch {
                    try {
                        val result = LocalOAuthClient.completeCommandCodeLogin(keyDraft)
                        upsertOAuthProvider(agent, preset, result)
                        busy = false
                        onDismiss()
                    } catch (err: Throwable) {
                        busy = false
                        errorText = (err as? LocalOAuthException)?.text ?: err.message ?: "验证失败"
                    }
                }
            }
        },
        dismissButton = {
            TextButton(onClick = onDismiss) { Text("取消") }
        },
    )
}

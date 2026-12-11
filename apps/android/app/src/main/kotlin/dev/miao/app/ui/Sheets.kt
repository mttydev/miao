package dev.miao.app.ui

import android.annotation.SuppressLint
import android.content.Intent
import android.graphics.Bitmap
import android.net.Uri
import android.webkit.CookieManager
import android.webkit.WebChromeClient
import android.webkit.WebResourceRequest
import android.webkit.WebView
import android.webkit.WebViewClient
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.CheckCircle
import androidx.compose.material.icons.rounded.ChevronRight
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material.icons.rounded.CloudDone
import androidx.compose.material.icons.rounded.DesktopWindows
import androidx.compose.material.icons.rounded.ExpandMore
import androidx.compose.material.icons.rounded.Login
import androidx.compose.material.icons.rounded.Refresh
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Card
import androidx.compose.material3.Checkbox
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import com.journeyapps.barcodescanner.ScanContract
import com.journeyapps.barcodescanner.ScanOptions
import dev.miao.app.AppModel
import dev.miao.app.HostClient
import dev.miao.app.ModelChoice
import dev.miao.app.R
import kotlinx.coroutines.launch

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun AccountDialog(model: AppModel, onDismiss: () -> Unit) {
    val palette = LocalMiaoPalette.current
    val context = LocalContext.current
    val sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true)

    var showAdvanced by rememberSaveable { mutableStateOf(false) }
    var showEnrollment by rememberSaveable { mutableStateOf(false) }
    var oauthUrl by rememberSaveable { mutableStateOf<String?>(null) }
    var origin by rememberSaveable { mutableStateOf(if (model.accountURL == model.defaultAccountURL) "" else model.accountURL) }
    var email by rememberSaveable { mutableStateOf("") }
    var password by rememberSaveable { mutableStateOf("") }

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
                .padding(bottom = 26.dp),
            verticalArrangement = Arrangement.spacedBy(14.dp),
        ) {
            Text(
                text = "远程控制账号",
                fontSize = 18.sp,
                fontWeight = FontWeight.SemiBold,
                color = palette.primaryText,
                textAlign = TextAlign.Center,
                modifier = Modifier.fillMaxWidth(),
            )

            if (!model.accountSignedIn) {
                // Primary one-tap GitHub login card (default mhub: https://hub.mtty.dev, matching iOS!)
                Surface(
                    shape = RoundedCornerShape(18.dp),
                    color = palette.cardBackground,
                    border = BorderStroke(0.75.dp, palette.hairline),
                    modifier = Modifier.fillMaxWidth(),
                ) {
                    Column(
                        modifier = Modifier.padding(18.dp),
                        horizontalAlignment = Alignment.CenterHorizontally,
                        verticalArrangement = Arrangement.spacedBy(12.dp),
                    ) {
                        Box(
                            contentAlignment = Alignment.Center,
                            modifier = Modifier.size(52.dp).background(palette.accent.copy(alpha = 0.12f), CircleShape),
                        ) {
                            Icon(Icons.Rounded.DesktopWindows, contentDescription = null, tint = palette.accent, modifier = Modifier.size(28.dp))
                        }
                        Text(
                            "使用 GitHub 一键连接电脑",
                            fontSize = 17.sp,
                            fontWeight = FontWeight.Bold,
                            color = palette.primaryText,
                            textAlign = TextAlign.Center,
                        )
                        Text(
                            "手机和电脑登录同一个 GitHub 账号即可自动发现并端到端加密连接，默认通过 mhub (${model.defaultAccountURL.removePrefix("https://")}) 通信，无需扫码或手动配置。",
                            fontSize = 13.5.sp,
                            lineHeight = 20.sp,
                            color = palette.secondaryText,
                            textAlign = TextAlign.Center,
                        )

                        model.accountError?.let { err ->
                            Surface(
                                shape = RoundedCornerShape(10.dp),
                                color = MiaoRed.copy(alpha = 0.10f),
                                modifier = Modifier.fillMaxWidth(),
                            ) {
                                Text(err, color = MiaoRed, fontSize = 12.5.sp, modifier = Modifier.padding(10.dp))
                            }
                        }

                        Button(
                            onClick = {
                                model.startOAuthSignIn(origin, "github") { url ->
                                    oauthUrl = url
                                }
                            },
                            enabled = !model.accountBusy,
                            shape = RoundedCornerShape(14.dp),
                            colors = ButtonDefaults.buttonColors(containerColor = palette.accent, contentColor = Color.White),
                            modifier = Modifier.fillMaxWidth().height(50.dp),
                        ) {
                            if (model.accountBusy) {
                                CircularProgressIndicator(color = Color.White, strokeWidth = 2.dp, modifier = Modifier.size(18.dp))
                                Spacer(Modifier.size(8.dp))
                                Text("正在连接 GitHub…", fontWeight = FontWeight.SemiBold, fontSize = 15.sp)
                            } else {
                                Icon(Icons.Rounded.Login, contentDescription = null, modifier = Modifier.size(19.dp))
                                Spacer(Modifier.size(8.dp))
                                Text("使用 GitHub 登录", fontWeight = FontWeight.SemiBold, fontSize = 15.sp)
                            }
                        }
                    }
                }

                // Collapsed Advanced self-hosted / email login
                Surface(
                    shape = RoundedCornerShape(18.dp),
                    color = palette.cardBackground,
                    border = BorderStroke(0.75.dp, palette.hairline),
                    modifier = Modifier.fillMaxWidth(),
                ) {
                    Column {
                        Row(
                            modifier = Modifier
                                .fillMaxWidth()
                                .clickable { showAdvanced = !showAdvanced }
                                .padding(horizontal = 16.dp, vertical = 14.dp),
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.SpaceBetween,
                        ) {
                            Text("高级选项（自建中继 / 邮箱密码登录）", fontSize = 14.sp, color = palette.secondaryText)
                            Icon(
                                if (showAdvanced) Icons.Rounded.ExpandMore else Icons.Rounded.ChevronRight,
                                contentDescription = null,
                                tint = palette.tertiaryText,
                                modifier = Modifier.size(18.dp),
                            )
                        }
                        AnimatedVisibility(visible = showAdvanced) {
                            Column(
                                modifier = Modifier.padding(horizontal = 16.dp).padding(bottom = 16.dp),
                                verticalArrangement = Arrangement.spacedBy(10.dp),
                            ) {
                                HorizontalDivider(color = palette.hairline)
                                OutlinedTextField(
                                    value = origin,
                                    onValueChange = { origin = it },
                                    label = { Text("自定义中继地址（留空默认 mhub）") },
                                    placeholder = { Text(model.defaultAccountURL) },
                                    singleLine = true,
                                    modifier = Modifier.fillMaxWidth(),
                                )
                                OutlinedTextField(
                                    value = email,
                                    onValueChange = { email = it },
                                    label = { Text(stringResource(R.string.account_email)) },
                                    singleLine = true,
                                    modifier = Modifier.fillMaxWidth(),
                                )
                                OutlinedTextField(
                                    value = password,
                                    onValueChange = { password = it },
                                    label = { Text(stringResource(R.string.account_password)) },
                                    singleLine = true,
                                    visualTransformation = PasswordVisualTransformation(),
                                    modifier = Modifier.fillMaxWidth(),
                                )
                                OutlinedButton(
                                    onClick = {
                                        model.signIn(origin, email, password)
                                        password = ""
                                    },
                                    enabled = !model.accountBusy && email.isNotBlank() && password.isNotBlank(),
                                    shape = RoundedCornerShape(12.dp),
                                    modifier = Modifier.fillMaxWidth(),
                                ) { Text("使用邮箱密码登录") }
                            }
                        }
                    }
                }
            } else {
                // Signed-in status card
                Surface(
                    shape = RoundedCornerShape(18.dp),
                    color = palette.cardBackground,
                    border = BorderStroke(0.75.dp, palette.hairline),
                    modifier = Modifier.fillMaxWidth(),
                ) {
                    Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
                        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                            Box(
                                contentAlignment = Alignment.Center,
                                modifier = Modifier.size(38.dp).background(MiaoGreen.copy(alpha = 0.14f), CircleShape),
                            ) {
                                Icon(Icons.Rounded.CloudDone, contentDescription = null, tint = MiaoGreen, modifier = Modifier.size(22.dp))
                            }
                            Column(Modifier.weight(1f)) {
                                Text("已登录远程控制账号 · 自动续期免重登", fontSize = 15.sp, fontWeight = FontWeight.SemiBold, color = palette.primaryText)
                                Text(
                                    model.accountURL.ifBlank { model.defaultAccountURL },
                                    fontSize = 12.sp,
                                    fontFamily = FontFamily.Monospace,
                                    color = palette.secondaryText,
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis,
                                )
                            }
                        }

                        model.accountError?.let { err ->
                            Text(err, color = MiaoRed, fontSize = 12.5.sp)
                        }

                        Row(horizontalArrangement = Arrangement.spacedBy(8.dp), modifier = Modifier.fillMaxWidth()) {
                            BlueDoneButton(
                                label = if (model.accountBusy) "正在连接…" else "自动连接我的电脑",
                                enabled = !model.accountBusy && !model.enrollmentBusy,
                                modifier = Modifier.weight(1f).height(44.dp),
                            ) {
                                model.connectAccountDevices()
                            }
                            OutlinedButton(
                                onClick = { model.refreshDirectory() },
                                enabled = !model.accountBusy,
                                shape = RoundedCornerShape(14.dp),
                                modifier = Modifier.height(44.dp),
                            ) {
                                Icon(Icons.Rounded.Refresh, contentDescription = "刷新", modifier = Modifier.size(18.dp))
                            }
                        }
                    }
                }

                // Discovered computers card
                Surface(
                    shape = RoundedCornerShape(18.dp),
                    color = palette.cardBackground,
                    border = BorderStroke(0.75.dp, palette.hairline),
                    modifier = Modifier.fillMaxWidth(),
                ) {
                    Column(Modifier.padding(vertical = 6.dp)) {
                        Text(
                            "同账号下的电脑 (${model.discoveredHosts.size})",
                            fontSize = 12.5.sp,
                            fontWeight = FontWeight.SemiBold,
                            color = palette.secondaryText,
                            modifier = Modifier.padding(horizontal = 16.dp, vertical = 8.dp),
                        )
                        if (model.discoveredHosts.isEmpty()) {
                            Text(
                                "暂未发现已注册的电脑。请在电脑端运行 miao remote setup 登录同一 GitHub 账号后点击刷新。",
                                fontSize = 13.sp,
                                lineHeight = 19.sp,
                                color = palette.secondaryText,
                                modifier = Modifier.padding(horizontal = 16.dp, vertical = 8.dp),
                            )
                        } else {
                            model.discoveredHosts.forEachIndexed { idx, host ->
                                if (idx > 0) HorizontalDivider(color = palette.hairline, modifier = Modifier.padding(horizontal = 16.dp))
                                val connected = model.hosts.any { it.host.target.hostID == host.hostID }
                                Row(
                                    modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 11.dp),
                                    verticalAlignment = Alignment.CenterVertically,
                                    horizontalArrangement = Arrangement.spacedBy(10.dp),
                                ) {
                                    Box(
                                        Modifier
                                            .size(9.dp)
                                            .background(if (host.online) MiaoGreen else palette.tertiaryText, CircleShape),
                                    )
                                    Column(Modifier.weight(1f)) {
                                        Text(host.name, fontSize = 14.5.sp, fontWeight = FontWeight.Medium, color = palette.primaryText)
                                        Text(
                                            when {
                                                connected && host.online -> "已自动连接 · 在线"
                                                connected -> "已授权 · 离线"
                                                host.online -> "在线 · 点击上方「自动连接我的电脑」接入"
                                                else -> "离线"
                                            },
                                            fontSize = 12.sp,
                                            color = palette.secondaryText,
                                        )
                                    }
                                    if (connected) {
                                        Icon(Icons.Rounded.CheckCircle, contentDescription = null, tint = MiaoGreen, modifier = Modifier.size(18.dp))
                                    }
                                }
                            }
                        }
                    }
                }

                // Advanced manual enrollment (collapsed by default)
                Surface(
                    shape = RoundedCornerShape(18.dp),
                    color = palette.cardBackground,
                    border = BorderStroke(0.75.dp, palette.hairline),
                    modifier = Modifier.fillMaxWidth(),
                ) {
                    Column {
                        Row(
                            modifier = Modifier
                                .fillMaxWidth()
                                .clickable { showEnrollment = !showEnrollment }
                                .padding(horizontal = 16.dp, vertical = 13.dp),
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.SpaceBetween,
                        ) {
                            Text("高级：手动设备签名与注册码", fontSize = 14.sp, color = palette.secondaryText)
                            Icon(
                                if (showEnrollment) Icons.Rounded.ExpandMore else Icons.Rounded.ChevronRight,
                                contentDescription = null,
                                tint = palette.tertiaryText,
                                modifier = Modifier.size(18.dp),
                            )
                        }
                        AnimatedVisibility(visible = showEnrollment) {
                            Column(
                                modifier = Modifier.padding(horizontal = 16.dp).padding(bottom = 16.dp),
                                verticalArrangement = Arrangement.spacedBy(8.dp),
                            ) {
                                HorizontalDivider(color = palette.hairline)
                                Row(verticalAlignment = Alignment.CenterVertically) {
                                    Checkbox(
                                        checked = model.enrollmentSignerConsent,
                                        onCheckedChange = { model.enrollmentSignerConsent = it },
                                    )
                                    Text(stringResource(R.string.enrollment_confirm_statement), fontSize = 12.sp, color = palette.primaryText)
                                }
                                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                                    OutlinedButton(
                                        onClick = { model.initializeAccountSigner() },
                                        enabled = model.enrollmentSignerConsent && !model.enrollmentBusy,
                                    ) { Text(stringResource(R.string.enrollment_init_signer)) }
                                    OutlinedButton(
                                        onClick = { model.createEnrollmentRequest() },
                                        enabled = !model.enrollmentBusy,
                                    ) { Text(stringResource(R.string.enrollment_gen_code)) }
                                }
                                if (model.enrollmentSigner.isNotEmpty()) {
                                    Text(stringResource(R.string.enrollment_signer_key, model.enrollmentSigner), fontSize = 10.sp, fontFamily = FontFamily.Monospace, color = palette.primaryText)
                                }
                                if (model.enrollmentRequest.isNotEmpty()) {
                                    Text(stringResource(R.string.enrollment_local_code), fontSize = 11.sp, color = palette.secondaryText)
                                    Text(model.enrollmentRequest, fontFamily = FontFamily.Monospace, fontSize = 9.sp, color = palette.primaryText)
                                }
                                OutlinedTextField(
                                    value = model.enrollmentIncoming,
                                    onValueChange = { model.enrollmentIncoming = it },
                                    label = { Text(stringResource(R.string.enrollment_new_code_label)) },
                                    modifier = Modifier.fillMaxWidth(),
                                    maxLines = 4,
                                )
                                OutlinedButton(
                                    onClick = { model.approveEnrollmentRequest() },
                                    enabled = !model.enrollmentBusy,
                                ) { Text(stringResource(R.string.enrollment_approve_device)) }
                                if (model.enrollmentResponse.isNotEmpty()) {
                                    Text(stringResource(R.string.enrollment_result_label), fontSize = 11.sp, color = palette.secondaryText)
                                    Text(model.enrollmentResponse, fontFamily = FontFamily.Monospace, fontSize = 9.sp, color = palette.primaryText)
                                }
                                OutlinedTextField(
                                    value = model.enrollmentApproved,
                                    onValueChange = { model.enrollmentApproved = it },
                                    label = { Text(stringResource(R.string.enrollment_paste_result)) },
                                    modifier = Modifier.fillMaxWidth(),
                                    maxLines = 4,
                                )
                                OutlinedTextField(
                                    value = model.enrollmentPin,
                                    onValueChange = { model.enrollmentPin = it },
                                    label = { Text(stringResource(R.string.enrollment_signer_key_label)) },
                                    modifier = Modifier.fillMaxWidth(),
                                    singleLine = true,
                                )
                                Row(verticalAlignment = Alignment.CenterVertically) {
                                    Checkbox(
                                        checked = model.enrollmentIndependentPin,
                                        onCheckedChange = { model.enrollmentIndependentPin = it },
                                    )
                                    Text(stringResource(R.string.enrollment_verify_statement), fontSize = 12.sp, color = palette.primaryText)
                                }
                                OutlinedButton(
                                    onClick = { model.receiveEnrollmentApproval() },
                                    enabled = !model.enrollmentBusy,
                                ) { Text(stringResource(R.string.enrollment_finish)) }
                                model.enrollmentError?.let { Text(it, color = MiaoRed, fontSize = 12.sp) }
                                if (model.enrollmentComplete) {
                                    Text(stringResource(R.string.enrollment_done), color = MiaoGreen, fontSize = 12.sp)
                                }
                                if (model.enrollmentBusy) {
                                    Text(stringResource(R.string.enrollment_busy), fontSize = 12.sp, color = palette.secondaryText)
                                }
                            }
                        }
                    }
                }

                // Sign out button
                Surface(
                    shape = RoundedCornerShape(18.dp),
                    color = palette.cardBackground,
                    border = BorderStroke(0.75.dp, palette.hairline),
                    modifier = Modifier
                        .fillMaxWidth()
                        .clip(RoundedCornerShape(18.dp))
                        .clickable(enabled = !model.accountBusy) {
                            ThemePrefs.setRemoteEnabled(context, false)
                            model.signOut()
                        },
                ) {
                    Text(
                        text = stringResource(R.string.account_sign_out),
                        color = MiaoRed,
                        fontSize = 15.5.sp,
                        fontWeight = FontWeight.Medium,
                        textAlign = TextAlign.Center,
                        modifier = Modifier.fillMaxWidth().padding(vertical = 14.dp),
                    )
                }
            }
        }
    }

    oauthUrl?.let { authUrl ->
        OAuthWebViewDialog(
            url = authUrl,
            onCallback = { uri ->
                oauthUrl = null
                val code = uri.getQueryParameter("code")
                val err = uri.getQueryParameter("error_description") ?: uri.getQueryParameter("error")
                when {
                    !code.isNullOrBlank() -> {
                        ThemePrefs.setRemoteEnabled(context, true)
                        model.completeOAuthSignIn(code)
                    }
                    !err.isNullOrBlank() -> model.failOAuthSignIn(err)
                }
            },
            onOpenExternal = {
                oauthUrl = null
                runCatching {
                    val browserIntent = Intent(Intent.ACTION_VIEW, Uri.parse(authUrl))
                        .addFlags(Intent.FLAG_ACTIVITY_NO_HISTORY)
                        .putExtra(android.provider.Browser.EXTRA_APPLICATION_ID, context.packageName)
                    context.startActivity(browserIntent)
                }.onFailure {
                    model.accountError = "无法打开浏览器完成 GitHub 登录"
                }
            },
            onDismiss = { oauthUrl = null },
        )
    }
}

@SuppressLint("SetJavaScriptEnabled")
@Composable
fun OAuthWebViewDialog(
    url: String,
    onCallback: (Uri) -> Unit,
    onOpenExternal: () -> Unit,
    onDismiss: () -> Unit,
) {
    val palette = LocalMiaoPalette.current
    var progress by remember { mutableIntStateOf(15) }
    var webViewRef by remember { mutableStateOf<WebView?>(null) }

    DisposableEffect(Unit) {
        onDispose {
            webViewRef?.apply {
                stopLoading()
                destroy()
            }
            webViewRef = null
        }
    }

    Dialog(
        onDismissRequest = onDismiss,
        properties = DialogProperties(usePlatformDefaultWidth = false, dismissOnBackPress = true, dismissOnClickOutside = false),
    ) {
        Surface(color = palette.canvas, modifier = Modifier.fillMaxSize()) {
            Column(Modifier.fillMaxSize().statusBarsPadding().navigationBarsPadding().imePadding()) {
                Row(
                    modifier = Modifier.fillMaxWidth().padding(horizontal = 8.dp, vertical = 6.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    IconButton(onClick = onDismiss) {
                        Icon(Icons.Rounded.Close, contentDescription = "关闭", tint = palette.primaryText)
                    }
                    Column(Modifier.weight(1f)) {
                        Text("GitHub 账号登录", fontSize = 16.sp, fontWeight = FontWeight.SemiBold, color = palette.primaryText)
                        Text("应用内安全验证 · 避免浏览器重复跳转", fontSize = 11.5.sp, color = palette.secondaryText)
                    }
                    TextButton(onClick = onOpenExternal) {
                        Text("外部浏览器", fontSize = 13.sp, color = palette.accent)
                    }
                }
                if (progress < 100) {
                    LinearProgressIndicator(
                        progress = { (progress / 100f).coerceIn(0.05f, 1f) },
                        color = palette.accent,
                        trackColor = palette.hairline,
                        modifier = Modifier.fillMaxWidth().height(2.dp),
                    )
                } else {
                    HorizontalDivider(color = palette.hairline)
                }
                AndroidView(
                    modifier = Modifier.weight(1f).fillMaxWidth(),
                    factory = { ctx ->
                        var handled = false
                        WebView(ctx).apply {
                            webViewRef = this
                            settings.javaScriptEnabled = true
                            settings.domStorageEnabled = true
                            settings.databaseEnabled = true
                            settings.useWideViewPort = true
                            settings.loadWithOverviewMode = true
                            CookieManager.getInstance().setAcceptCookie(true)
                            CookieManager.getInstance().setAcceptThirdPartyCookies(this, true)
                            webChromeClient = object : WebChromeClient() {
                                override fun onProgressChanged(view: WebView?, newProgress: Int) {
                                    progress = newProgress
                                }
                            }
                            webViewClient = object : WebViewClient() {
                                private fun intercept(target: Uri?): Boolean {
                                    val uri = target ?: return false
                                    if (!uri.scheme.equals("miao", ignoreCase = true)) return false
                                    if (!handled) {
                                        handled = true
                                        stopLoading()
                                        post { onCallback(uri) }
                                    }
                                    return true
                                }

                                override fun shouldOverrideUrlLoading(view: WebView?, request: WebResourceRequest?): Boolean =
                                    intercept(request?.url)

                                override fun onPageStarted(view: WebView?, pageUrl: String?, favicon: Bitmap?) {
                                    if (pageUrl != null && pageUrl.startsWith("miao://", ignoreCase = true)) {
                                        intercept(Uri.parse(pageUrl))
                                    }
                                }
                            }
                            loadUrl(url)
                        }
                    },
                )
            }
        }
    }
}

@Composable
fun PairingDialog(model: AppModel, initialLink: String, onDismiss: () -> Unit) {
    var link by rememberSaveable { mutableStateOf(initialLink) }
    val defaultLabel = stringResource(R.string.pairing_default_device)
    var label by rememberSaveable { mutableStateOf(defaultLabel) }
    val scanPrompt = stringResource(R.string.pairing_scan_prompt)
    val scanLauncher = rememberLauncherForActivityResult(ScanContract()) { result ->
        result.contents?.let { link = it }
    }
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(stringResource(R.string.pairing_title)) },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                OutlinedTextField(
                    value = link,
                    onValueChange = { link = it },
                    label = { Text(stringResource(R.string.pairing_link_label)) },
                    modifier = Modifier.fillMaxWidth(),
                    maxLines = 3,
                )
                OutlinedTextField(
                    value = label,
                    onValueChange = { label = it },
                    label = { Text(stringResource(R.string.pairing_device_label)) },
                    singleLine = true,
                )
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    OutlinedButton(onClick = {
                        scanLauncher.launch(
                            ScanOptions().apply {
                                setDesiredBarcodeFormats(ScanOptions.QR_CODE)
                                setPrompt(scanPrompt)
                                setBeepEnabled(false)
                                setOrientationLocked(false)
                            },
                        )
                    }) { Text(stringResource(R.string.pairing_scan)) }
                    Button(
                        onClick = { model.pair(link, label) },
                        enabled = link.isNotBlank() && !model.pairingBusy(),
                    ) { Text(stringResource(R.string.pairing_start)) }
                }
                model.pairing?.let { Text(it, fontSize = 13.sp) }
                model.fingerprint?.let {
                    Text(stringResource(R.string.pairing_fingerprint, it), fontSize = 10.sp, fontFamily = FontFamily.Monospace)
                }
            }
        },
        confirmButton = {
            TextButton(onClick = {
                model.cancelPairing()
                onDismiss()
            }) { Text(stringResource(R.string.common_cancel)) }
        },
    )
}

@Composable
fun ProvidersDialog(client: HostClient, onDismiss: () -> Unit) {
    val scope = rememberCoroutineScope()
    var keyProvider by remember { mutableStateOf<String?>(null) }
    var apiKey by remember { mutableStateOf("") }

    if (keyProvider != null) {
        AlertDialog(
            onDismissRequest = { keyProvider = null },
            title = { Text(stringResource(R.string.providers_title)) },
            text = {
                Column {
                    Text(stringResource(R.string.providers_key_note), fontSize = 12.sp)
                    OutlinedTextField(
                        value = apiKey,
                        onValueChange = { apiKey = it },
                        label = { Text("API Key") },
                        visualTransformation = PasswordVisualTransformation(),
                        singleLine = true,
                    )
                }
            },
            confirmButton = {
                TextButton(onClick = {
                    val provider = keyProvider
                    keyProvider = null
                    if (provider != null) scope.launch { client.connectProviderKey(provider, apiKey) }
                    apiKey = ""
                }) { Text(stringResource(R.string.common_save)) }
            },
            dismissButton = {
                TextButton(onClick = {
                    keyProvider = null
                    apiKey = ""
                }) { Text(stringResource(R.string.common_cancel)) }
            },
        )
    }

    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(stringResource(R.string.providers_list_title)) },
        text = {
            Column(
                modifier = Modifier.heightIn(max = 480.dp).verticalScroll(rememberScrollState()),
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                client.providersError?.let { Text(it, color = MaterialTheme.colorScheme.error, fontSize = 12.sp) }
                val directory = client.providers
                if (directory == null) {
                    Text(stringResource(R.string.diff_loading), fontSize = 12.sp)
                    return@Column
                }
                directory.providers.forEach { provider ->
                    Card(modifier = Modifier.fillMaxWidth()) {
                        Column(Modifier.padding(10.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                            Text(provider.name, style = MaterialTheme.typography.titleSmall)
                            val status = if (provider.connected) stringResource(R.string.provider_status_connected) else stringResource(R.string.provider_status_disconnected)
                            Text(
                                status + if (provider.allowsKey) stringResource(R.string.provider_has_key) else "",
                                fontSize = 11.sp,
                            )
                            if (provider.editable) {
                                Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                                    OutlinedButton(onClick = { keyProvider = provider.id }) { Text(stringResource(R.string.providers_connect_key)) }
                                    OutlinedButton(onClick = {
                                        scope.launch { client.disconnectProvider(provider.id) }
                                    }) { Text(stringResource(R.string.local_mcp_disconnect)) }
                                }
                            }
                        }
                    }
                }
                HorizontalDivider()
                Text(stringResource(R.string.providers_default_model), style = MaterialTheme.typography.titleSmall)
                directory.selected?.let { Text(stringResource(R.string.providers_current, it.name), fontSize = 12.sp) }
                directory.providers.forEach { provider ->
                    val models = directory.modelsOf(provider.id)
                    if (models.isEmpty()) return@forEach
                    Text(provider.name, fontSize = 11.sp, color = MaterialTheme.colorScheme.onSurfaceVariant)
                    models.take(12).forEach { model: ModelChoice ->
                        val selected = directory.selected?.key == model.key
                        TextButton(onClick = {
                            scope.launch { client.setDefaultModel(model) }
                        }) { Text((if (selected) "✓ " else "") + model.name) }
                    }
                }
            }
        },
        confirmButton = { TextButton(onClick = onDismiss) { Text(stringResource(R.string.common_close)) } },
    )
}

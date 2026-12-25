package dev.miao.app.ui

import android.content.ClipData
import android.content.ContentValues
import android.content.Context
import android.content.Intent
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.Color as AndroidColor
import android.graphics.pdf.PdfRenderer
import android.net.Uri
import android.os.Build
import android.os.Environment
import android.os.ParcelFileDescriptor
import android.provider.MediaStore
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.gestures.detectTransformGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.AudioFile
import androidx.compose.material.icons.rounded.BrokenImage
import androidx.compose.material.icons.rounded.Check
import androidx.compose.material.icons.rounded.CheckCircle
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material.icons.rounded.Code
import androidx.compose.material.icons.rounded.ContentCopy
import androidx.compose.material.icons.rounded.Description
import androidx.compose.material.icons.rounded.Download
import androidx.compose.material.icons.rounded.Error
import androidx.compose.material.icons.rounded.FolderZip
import androidx.compose.material.icons.rounded.Image
import androidx.compose.material.icons.rounded.OpenInNew
import androidx.compose.material.icons.rounded.PhotoLibrary
import androidx.compose.material.icons.rounded.PictureAsPdf
import androidx.compose.material.icons.rounded.Share
import androidx.compose.material.icons.rounded.Slideshow
import androidx.compose.material.icons.rounded.TableChart
import androidx.compose.material.icons.rounded.VideoFile
import androidx.compose.material.icons.rounded.Visibility
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import androidx.core.content.FileProvider
import dev.miao.app.HostClient
import dev.miao.app.RemoteDownloadedFile
import dev.miao.app.RemoteFileMetadata
import dev.miao.app.RemoteFileProbeResult
import dev.miao.app.RemoteFileReference
import dev.miao.app.formatFileSize
import dev.miao.app.pathLastComponent
import dev.miao.core.RemoteRPCException
import java.io.File
import java.util.Locale
import android.webkit.WebView
import androidx.compose.ui.viewinterop.AndroidView
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Semaphore
import kotlinx.coroutines.sync.withPermit
import kotlinx.coroutines.withContext

private val remoteThumbnailDownloadSemaphore = Semaphore(3)

object RemoteSentThumbnailCache {
    private const val CAPACITY = 80
    private val map = LinkedHashMap<String, ImageBitmap>(CAPACITY, 0.75f, true)

    @Synchronized
    fun get(key: String): ImageBitmap? = map[key]

    @Synchronized
    fun put(key: String, bitmap: ImageBitmap) {
        map[key] = bitmap
        while (map.size > CAPACITY) {
            val eldest = map.entries.iterator().next().key
            map.remove(eldest)
        }
    }
}

private fun decodeSampledBitmap(file: File, maxDim: Int): Bitmap? {
    if (!file.exists() || file.length() <= 0L) return null
    val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
    BitmapFactory.decodeFile(file.absolutePath, bounds)
    val w = bounds.outWidth
    val h = bounds.outHeight
    if (w <= 0 || h <= 0) return null
    var sample = 1
    while ((w / sample) > maxDim || (h / sample) > maxDim) {
        sample *= 2
    }
    val opts = BitmapFactory.Options().apply { inSampleSize = sample }
    return runCatching { BitmapFactory.decodeFile(file.absolutePath, opts) }.getOrNull()
}

fun fileCardIconStyle(extension: String): Pair<ImageVector, Color> = when (extension.lowercase(Locale.ROOT)) {
    "pdf" -> Icons.Rounded.PictureAsPdf to MiaoRed
    "png", "jpg", "jpeg", "gif", "webp", "heic", "heif", "svg" -> Icons.Rounded.Image to MiaoBlue
    "mp4", "mov", "webm", "m4v", "mkv" -> Icons.Rounded.VideoFile to MiaoPurple
    "mp3", "m4a", "wav" -> Icons.Rounded.AudioFile to Color(0xFFFF2D55)
    "zip", "tar", "gz", "tgz" -> Icons.Rounded.FolderZip to MiaoOrange
    "xls", "xlsx", "csv" -> Icons.Rounded.TableChart to MiaoGreen
    "ppt", "pptx" -> Icons.Rounded.Slideshow to MiaoOrange
    "swift", "ts", "tsx", "js", "jsx", "py", "rs", "go", "json", "yaml", "yml", "sh", "sql", "html", "xml", "kt", "java" ->
        Icons.Rounded.Code to MiaoIndigo
    else -> Icons.Rounded.Description to MiaoBlue
}

@Composable
fun RemoteSentImageStrip(
    references: List<RemoteFileReference>,
    client: HostClient,
    onPreview: (RemoteDownloadedFile) -> Unit,
    modifier: Modifier = Modifier,
) {
    if (references.isEmpty()) return
    if (references.size == 1) {
        RemoteSentImageThumbnail(
            reference = references.first(),
            client = client,
            single = true,
            onPreview = onPreview,
            modifier = modifier,
        )
    } else {
        Column(
            modifier = modifier,
            horizontalAlignment = Alignment.End,
            verticalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            references.chunked(2).forEach { rowRefs ->
                Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                    for (ref in rowRefs) {
                        RemoteSentImageThumbnail(
                            reference = ref,
                            client = client,
                            single = false,
                            onPreview = onPreview,
                        )
                    }
                }
            }
        }
    }
}

@Composable
private fun RemoteSentImageThumbnail(
    reference: RemoteFileReference,
    client: HostClient,
    single: Boolean,
    onPreview: (RemoteDownloadedFile) -> Unit,
    modifier: Modifier = Modifier,
) {
    val palette = LocalMiaoPalette.current
    val scope = rememberCoroutineScope()
    val cacheKey = "${client.record.host.target.hostID}|${reference.path}"
    var thumbnail by remember(cacheKey) { mutableStateOf(RemoteSentThumbnailCache.get(cacheKey)) }
    var downloadedFile by remember(cacheKey) { mutableStateOf(client.cachedDownloadedFile(reference.path)) }
    var loading by remember(cacheKey) { mutableStateOf(false) }
    var failed by remember(cacheKey) { mutableStateOf(false) }

    LaunchedEffect(cacheKey, client.ready) {
        val cached = client.cachedDownloadedFile(reference.path)
        if (cached != null) {
            downloadedFile = cached
            if (thumbnail == null) {
                val decoded = withContext(Dispatchers.IO) {
                    decodeSampledBitmap(cached.localFile, if (single) 800 else 440)?.asImageBitmap()
                }
                if (decoded != null) {
                    RemoteSentThumbnailCache.put(cacheKey, decoded)
                    thumbnail = decoded
                }
            }
            return@LaunchedEffect
        }
        if (!client.ready || loading) return@LaunchedEffect
        loading = true
        failed = false
        try {
            val file = remoteThumbnailDownloadSemaphore.withPermit {
                client.downloadRemoteFileToTemp(reference.path)
            }
            downloadedFile = file
            val decoded = withContext(Dispatchers.IO) {
                decodeSampledBitmap(file.localFile, if (single) 800 else 440)?.asImageBitmap()
            }
            if (decoded != null) {
                RemoteSentThumbnailCache.put(cacheKey, decoded)
                thumbnail = decoded
            }
        } catch (_: Throwable) {
            failed = true
        } finally {
            loading = false
        }
    }

    val shape = RoundedCornerShape(if (single) 16.dp else 12.dp)
    Surface(
        shape = shape,
        color = palette.subtleFill,
        border = BorderStroke(0.75.dp, palette.hairline),
        modifier = modifier
            .clip(shape)
            .clickable {
                val existing = downloadedFile ?: client.cachedDownloadedFile(reference.path)
                if (existing != null && client.isImmutableUploadPath(reference.path)) {
                    onPreview(existing)
                    return@clickable
                }
                if (!client.ready) {
                    if (existing != null) onPreview(existing)
                    return@clickable
                }
                if (loading) return@clickable
                loading = true
                failed = false
                scope.launch {
                    try {
                        val file = client.downloadRemoteFileToTemp(reference.path)
                        downloadedFile = file
                        val decoded = withContext(Dispatchers.IO) {
                            decodeSampledBitmap(file.localFile, if (single) 800 else 440)?.asImageBitmap()
                        }
                        if (decoded != null) {
                            RemoteSentThumbnailCache.put(cacheKey, decoded)
                            thumbnail = decoded
                        }
                        onPreview(file)
                    } catch (_: Throwable) {
                        if (existing != null) {
                            onPreview(existing)
                        } else {
                            failed = true
                        }
                    } finally {
                        loading = false
                    }
                }
            },
    ) {
        val img = thumbnail
        if (img != null) {
            if (single) {
                val ratio = (img.width.toFloat() / img.height.coerceAtLeast(1).toFloat()).coerceIn(0.6f, 1.8f)
                Image(
                    bitmap = img,
                    contentDescription = reference.label,
                    contentScale = ContentScale.Crop,
                    modifier = Modifier
                        .widthIn(min = 120.dp, max = 220.dp)
                        .aspectRatio(ratio),
                )
            } else {
                Image(
                    bitmap = img,
                    contentDescription = reference.label,
                    contentScale = ContentScale.Crop,
                    modifier = Modifier.size(112.dp),
                )
            }
        } else {
            Box(
                contentAlignment = Alignment.Center,
                modifier = Modifier.size(width = if (single) 168.dp else 112.dp, height = if (single) 132.dp else 112.dp),
            ) {
                Column(
                    horizontalAlignment = Alignment.CenterHorizontally,
                    verticalArrangement = Arrangement.spacedBy(6.dp),
                    modifier = Modifier.padding(horizontal = 10.dp),
                ) {
                    if (loading) {
                        CircularProgressIndicator(strokeWidth = 2.dp, color = palette.accent, modifier = Modifier.size(20.dp))
                    } else {
                        Icon(
                            imageVector = if (failed) Icons.Rounded.BrokenImage else Icons.Rounded.Image,
                            contentDescription = null,
                            tint = palette.secondaryText,
                            modifier = Modifier.size(24.dp),
                        )
                    }
                    Text(
                        text = reference.label,
                        fontSize = 11.sp,
                        color = palette.secondaryText,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
            }
        }
    }
}

@Composable
fun RemoteFileCardList(
    references: List<RemoteFileReference>,
    client: HostClient,
    onPreview: (RemoteDownloadedFile) -> Unit,
    modifier: Modifier = Modifier,
) {
    Column(modifier = modifier, verticalArrangement = Arrangement.spacedBy(8.dp)) {
        for (ref in references) {
            RemoteFileCard(reference = ref, client = client, onPreview = onPreview)
        }
    }
}

@Composable
private fun RemoteFileCard(
    reference: RemoteFileReference,
    client: HostClient,
    onPreview: (RemoteDownloadedFile) -> Unit,
) {
    val palette = LocalMiaoPalette.current
    val scope = rememberCoroutineScope()
    var probeResult by remember(reference.path) { mutableStateOf<RemoteFileProbeResult?>(null) }
    var downloading by remember(reference.path) { mutableStateOf(false) }
    var progress by remember(reference.path) { mutableFloatStateOf(0f) }
    var errorText by remember(reference.path) { mutableStateOf<String?>(null) }

    val effectiveProbe = probeResult ?: client.cachedRemoteFileProbe(reference.path)
    val metadata: RemoteFileMetadata? = (effectiveProbe as? RemoteFileProbeResult.Found)?.metadata

    LaunchedEffect(reference.path, client.ready) {
        if (!client.ready) return@LaunchedEffect
        if (probeResult is RemoteFileProbeResult.Found || probeResult is RemoteFileProbeResult.Missing) return@LaunchedEffect
        probeResult = client.probeRemoteFile(reference.path)
    }

    val isMissing = effectiveProbe == RemoteFileProbeResult.Missing
    val shouldShow = when (effectiveProbe) {
        is RemoteFileProbeResult.Found -> true
        RemoteFileProbeResult.Missing -> reference.explicit
        null, RemoteFileProbeResult.Unavailable -> reference.explicit
    }
    if (!shouldShow) return

    val displayName = metadata?.name ?: pathLastComponent(reference.path).ifEmpty { reference.label }
    val ext = displayName.substringAfterLast('.', "").lowercase(Locale.ROOT)
        .ifEmpty { reference.label.substringAfterLast('.', "").lowercase(Locale.ROOT) }
    val sizeText = metadata?.size?.let { formatFileSize(it) }.orEmpty()
    val (icon, tint) = fileCardIconStyle(ext)

    FileActionCard(
        name = displayName,
        extension = ext,
        sizeText = sizeText,
        icon = icon,
        tint = if (isMissing) palette.secondaryText else tint,
        downloading = downloading,
        progress = progress,
        enabled = !downloading && client.ready,
        statusHint = if (isMissing) "电脑上未找到该文件，点击重试" else null,
        errorText = errorText,
        onClick = {
            if (downloading) return@FileActionCard
            val targetPath = metadata?.path ?: reference.path
            val cached = client.cachedDownloadedFile(targetPath) ?: client.cachedDownloadedFile(reference.path)
            if (cached != null) {
                onPreview(cached)
                return@FileActionCard
            }
            downloading = true
            progress = 0.02f
            errorText = null
            scope.launch {
                try {
                    val downloaded = client.downloadRemoteFileToTemp(targetPath) { pct -> progress = pct }
                    client.cachedRemoteFileProbe(targetPath)?.let { probeResult = it }
                    downloading = false
                    onPreview(downloaded)
                } catch (err: Throwable) {
                    downloading = false
                    errorText = formatRemoteFilePreviewError(err)
                }
            }
        },
        modifier = Modifier.widthIn(max = 320.dp),
    )
}

internal fun formatRemoteFilePreviewError(err: Throwable): String {
    return when (err) {
        is RemoteRPCException.Rejected -> when (err.code) {
            "not_found" -> "电脑上找不到该文件（可能已移动或删除）"
            "forbidden" -> "电脑端无权限读取该路径"
            "unsupported", "unknown_method" -> "电脑端 miao-remote 版本过旧，请升级后重试"
            "invalid_request" -> "文件路径无效或超过预览大小限制"
            else -> "预览失败（${err.code}），请重试"
        }
        is RemoteRPCException.Disconnected -> "与电脑连接已断开，请重连后重试"
        is RemoteRPCException.Timeout -> "读取超时，请稍后重试"
        is RemoteRPCException.Overloaded -> "电脑端通道繁忙，请稍后重试"
        else -> "预览加载失败，请重试"
    }
}

@Composable
fun FileActionCard(
    name: String,
    extension: String,
    sizeText: String,
    icon: ImageVector,
    tint: Color,
    downloading: Boolean = false,
    progress: Float = 0f,
    enabled: Boolean = true,
    statusHint: String? = null,
    errorText: String? = null,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val palette = LocalMiaoPalette.current
    Column(modifier = modifier, verticalArrangement = Arrangement.spacedBy(4.dp)) {
        Surface(
            shape = RoundedCornerShape(14.dp),
            color = palette.cardBackground,
            border = BorderStroke(0.75.dp, palette.hairline),
            modifier = Modifier
                .fillMaxWidth()
                .clip(RoundedCornerShape(14.dp))
                .clickable(enabled = enabled, onClick = onClick),
        ) {
            Row(
                modifier = Modifier.padding(horizontal = 12.dp, vertical = 10.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                Box(
                    contentAlignment = Alignment.Center,
                    modifier = Modifier
                        .size(38.dp)
                        .clip(RoundedCornerShape(10.dp))
                        .background(tint.copy(alpha = 0.14f)),
                ) {
                    Icon(
                        imageVector = icon,
                        contentDescription = null,
                        tint = tint,
                        modifier = Modifier.size(20.dp),
                    )
                }
                Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                    Text(
                        text = name,
                        fontSize = 14.sp,
                        fontWeight = FontWeight.SemiBold,
                        color = palette.primaryText,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                    Row(horizontalArrangement = Arrangement.spacedBy(5.dp), verticalAlignment = Alignment.CenterVertically) {
                        if (extension.isNotEmpty()) {
                            Text(extension.uppercase(Locale.ROOT), fontSize = 11.5.sp, color = palette.secondaryText)
                        }
                        if (sizeText.isNotEmpty()) {
                            Text("· $sizeText", fontSize = 11.5.sp, color = palette.secondaryText)
                        }
                        if (downloading) {
                            Text("· ${(progress * 100).toInt()}%", fontSize = 11.5.sp, color = MiaoBlue)
                        } else if (!statusHint.isNullOrBlank()) {
                            Text("· $statusHint", fontSize = 11.5.sp, color = palette.secondaryText)
                        } else {
                            Text("· 点击预览", fontSize = 11.5.sp, color = palette.secondaryText)
                        }
                    }
                }
                if (downloading) {
                    CircularProgressIndicator(
                        progress = { progress.coerceIn(0.05f, 1f) },
                        strokeWidth = 2.2.dp,
                        color = MiaoBlue,
                        modifier = Modifier.size(18.dp),
                    )
                } else {
                    Icon(
                        imageVector = Icons.Rounded.Visibility,
                        contentDescription = "预览",
                        tint = palette.secondaryText,
                        modifier = Modifier.size(18.dp),
                    )
                }
            }
        }
        if (!errorText.isNullOrBlank()) {
            Text(
                text = errorText,
                fontSize = 11.5.sp,
                color = MiaoRed,
                modifier = Modifier.padding(start = 6.dp),
            )
        }
    }
}

@Composable
fun FilePreviewDialog(
    file: RemoteDownloadedFile,
    onDismiss: () -> Unit,
) {
    val palette = LocalMiaoPalette.current
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    var showRawSource by remember(file.localFile.absolutePath) { mutableStateOf(false) }
    var statusBanner by remember(file.localFile.absolutePath) { mutableStateOf<Pair<String, Boolean>?>(null) }
    var saving by remember { mutableStateOf(false) }
    var copiedText by remember { mutableStateOf(false) }

    val isInlineTextCandidate = file.size <= 4L * 1024L * 1024L && (file.isMarkdown || file.isPlainTextOrCode)
    val isSvgCandidate = file.isSvg && file.size <= 2L * 1024L * 1024L
    var inlineTextState by remember(file.localFile.absolutePath, file.size) { mutableStateOf<String?>(null) }
    var inlineTextLoaded by remember(file.localFile.absolutePath, file.size) { mutableStateOf(!isInlineTextCandidate && !isSvgCandidate) }
    LaunchedEffect(file.localFile.absolutePath, file.size) {
        if (isInlineTextCandidate || isSvgCandidate) {
            inlineTextState = withContext(Dispatchers.IO) {
                runCatching { file.localFile.readText(Charsets.UTF_8) }.getOrNull()
            }
            inlineTextLoaded = true
        }
    }
    val inlineTextContent = inlineTextState

    var fullImage by remember(file.localFile.absolutePath) { mutableStateOf<ImageBitmap?>(null) }
    var imageLoadFinished by remember(file.localFile.absolutePath) { mutableStateOf(false) }
    LaunchedEffect(file.localFile.absolutePath) {
        imageLoadFinished = false
        if (file.isImage && file.size <= 25L * 1024L * 1024L) {
            fullImage = withContext(Dispatchers.IO) {
                decodeSampledBitmap(file.localFile, 2400)?.asImageBitmap()
            }
        } else {
            fullImage = null
        }
        imageLoadFinished = true
    }

    LaunchedEffect(copiedText) {
        if (copiedText) {
            delay(1500)
            copiedText = false
        }
    }

    Dialog(
        onDismissRequest = onDismiss,
        properties = DialogProperties(usePlatformDefaultWidth = false),
    ) {
        Surface(color = palette.canvas, modifier = Modifier.fillMaxSize()) {
            Column(modifier = Modifier.fillMaxSize().statusBarsPadding().navigationBarsPadding()) {
                // Header
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(horizontal = 8.dp, vertical = 8.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                    IconButton(onClick = onDismiss) {
                        Icon(Icons.Rounded.Close, contentDescription = "关闭", tint = palette.primaryText)
                    }
                    Column(modifier = Modifier.weight(1f)) {
                        Text(
                            text = file.name,
                            fontSize = 15.5.sp,
                            fontWeight = FontWeight.SemiBold,
                            color = palette.primaryText,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                        Text(
                            text = formatFileSize(file.size),
                            fontSize = 11.5.sp,
                            color = palette.secondaryText,
                        )
                    }
                    if ((file.isMarkdown || file.isSvg) && inlineTextContent != null) {
                        TextButton(onClick = { showRawSource = !showRawSource }) {
                            Text(if (showRawSource) "渲染" else "源码", fontSize = 13.sp, color = MiaoBlue)
                        }
                    }
                    IconButton(onClick = { shareFileWithSystem(context, file) }) {
                        Icon(Icons.Rounded.Share, contentDescription = "分享文件", tint = palette.accent)
                    }
                }
                HorizontalDivider(color = palette.hairline)

                // Body
                Box(
                    modifier = Modifier
                        .weight(1f)
                        .fillMaxWidth()
                        .background(palette.subtleFill),
                ) {
                    when {
                        !inlineTextLoaded -> {
                            Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
                                CircularProgressIndicator(color = palette.accent)
                            }
                        }
                        file.isSvg && inlineTextContent != null && !showRawSource -> {
                            SvgPreviewBody(
                                svgContent = inlineTextContent,
                                isDark = palette.isDark,
                            )
                        }
                        inlineTextContent != null -> {
                            if (file.isMarkdown && !showRawSource) {
                                LazyMarkdownDocument(
                                    text = inlineTextContent,
                                    textColor = palette.primaryText,
                                    modifier = Modifier.fillMaxSize(),
                                )
                            } else {
                                LazyPlainTextDocument(
                                    text = inlineTextContent,
                                    textColor = palette.primaryText,
                                    modifier = Modifier.fillMaxSize(),
                                )
                            }
                        }
                        file.isImage -> {
                            val bmp = fullImage
                            if (bmp != null) {
                                ZoomableImageViewer(bitmap = bmp, contentDescription = file.name)
                            } else if (imageLoadFinished) {
                                Box(Modifier.fillMaxSize().padding(24.dp), contentAlignment = Alignment.Center) {
                                    Text(
                                        text = if (file.size > 25L * 1024L * 1024L) {
                                            "图片体积较大，请点击下方「保存到相册」或「用其他应用打开」查看"
                                        } else {
                                            "图片解码失败，请点击下方「保存到下载」或「分享」查看"
                                        },
                                        color = palette.secondaryText,
                                        fontSize = 13.5.sp,
                                    )
                                }
                            } else {
                                Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
                                    CircularProgressIndicator(color = palette.accent)
                                }
                            }
                        }
                        file.isPdf -> {
                            PdfPreviewBody(file = file.localFile)
                        }
                        else -> {
                            val (icon, tint) = fileCardIconStyle(file.extension)
                            Box(Modifier.fillMaxSize().padding(24.dp), contentAlignment = Alignment.Center) {
                                Surface(
                                    shape = RoundedCornerShape(20.dp),
                                    color = palette.cardBackground,
                                    border = BorderStroke(0.75.dp, palette.hairline),
                                    modifier = Modifier.fillMaxWidth(),
                                ) {
                                    Column(
                                        modifier = Modifier.padding(24.dp),
                                        horizontalAlignment = Alignment.CenterHorizontally,
                                        verticalArrangement = Arrangement.spacedBy(12.dp),
                                    ) {
                                        Box(
                                            contentAlignment = Alignment.Center,
                                            modifier = Modifier
                                                .size(64.dp)
                                                .clip(RoundedCornerShape(16.dp))
                                                .background(tint.copy(alpha = 0.14f)),
                                        ) {
                                            Icon(icon, contentDescription = null, tint = tint, modifier = Modifier.size(34.dp))
                                        }
                                        Text(
                                            text = file.name,
                                            fontSize = 16.sp,
                                            fontWeight = FontWeight.SemiBold,
                                            color = palette.primaryText,
                                            maxLines = 2,
                                            overflow = TextOverflow.Ellipsis,
                                        )
                                        Text(
                                            text = "${file.extension.uppercase(Locale.ROOT).ifEmpty { "FILE" }} · ${formatFileSize(file.size)}",
                                            fontSize = 13.sp,
                                            color = palette.secondaryText,
                                        )
                                        Text(
                                            text = "点击下方「用其他应用打开」或「保存到下载」查看此文件",
                                            fontSize = 12.5.sp,
                                            color = palette.secondaryText,
                                        )
                                    }
                                }
                            }
                        }
                    }
                }

                // Bottom action bar
                HorizontalDivider(color = palette.hairline)
                Column(
                    modifier = Modifier
                        .fillMaxWidth()
                        .background(palette.canvas)
                        .padding(horizontal = 16.dp, vertical = 12.dp),
                    horizontalAlignment = Alignment.CenterHorizontally,
                    verticalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    statusBanner?.let { (msg, isErr) ->
                        Row(
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(6.dp),
                        ) {
                            Icon(
                                imageVector = if (isErr) Icons.Rounded.Error else Icons.Rounded.CheckCircle,
                                contentDescription = null,
                                tint = if (isErr) MiaoRed else MiaoGreen,
                                modifier = Modifier.size(16.dp),
                            )
                            Text(
                                text = msg,
                                fontSize = 12.5.sp,
                                fontWeight = FontWeight.Medium,
                                color = if (isErr) MiaoRed else MiaoGreen,
                            )
                        }
                    }

                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(10.dp),
                    ) {
                        Button(
                            onClick = {
                                if (saving) return@Button
                                saving = true
                                scope.launch {
                                    val savedPath = withContext(Dispatchers.IO) { saveFileToDownloads(context, file) }
                                    saving = false
                                    statusBanner = if (savedPath != null) {
                                        "已保存到下载：$savedPath" to false
                                    } else {
                                        "保存失败，请改用右上角分享" to true
                                    }
                                }
                            },
                            enabled = !saving,
                            shape = CircleShape,
                            colors = ButtonDefaults.buttonColors(containerColor = MiaoBlue),
                            modifier = Modifier.weight(1f).height(44.dp),
                        ) {
                            Icon(Icons.Rounded.Download, contentDescription = null, modifier = Modifier.size(18.dp))
                            Spacer(Modifier.width(6.dp))
                            Text("保存到下载", fontSize = 14.sp, fontWeight = FontWeight.SemiBold)
                        }

                        when {
                            file.isImage || file.isVideo -> {
                                Surface(
                                    shape = CircleShape,
                                    color = MiaoBlue.copy(alpha = 0.12f),
                                    modifier = Modifier
                                        .weight(1f)
                                        .height(44.dp)
                                        .clip(CircleShape)
                                        .clickable(enabled = !saving) {
                                            saving = true
                                            scope.launch {
                                                val ok = withContext(Dispatchers.IO) { saveMediaToGallery(context, file) }
                                                saving = false
                                                statusBanner = if (ok) {
                                                    "已保存到系统相册" to false
                                                } else {
                                                    "存到相册失败，请改用保存到下载" to true
                                                }
                                            }
                                        },
                                ) {
                                    Row(
                                        verticalAlignment = Alignment.CenterVertically,
                                        horizontalArrangement = Arrangement.Center,
                                        modifier = Modifier.fillMaxSize(),
                                    ) {
                                        Icon(Icons.Rounded.PhotoLibrary, contentDescription = null, tint = MiaoBlue, modifier = Modifier.size(18.dp))
                                        Spacer(Modifier.width(6.dp))
                                        Text("存到相册", fontSize = 14.sp, fontWeight = FontWeight.SemiBold, color = MiaoBlue)
                                    }
                                }
                            }
                            inlineTextContent != null -> {
                                Surface(
                                    shape = CircleShape,
                                    color = MiaoBlue.copy(alpha = 0.12f),
                                    modifier = Modifier
                                        .weight(1f)
                                        .height(44.dp)
                                        .clip(CircleShape)
                                        .clickable {
                                            if (copyToClipboard(context, file.name, inlineTextContent)) {
                                                copiedText = true
                                                statusBanner = "已复制全文到剪贴板" to false
                                            } else {
                                                statusBanner = "文件过大，超出系统剪贴板限制，请改用「保存到下载」或「分享」" to true
                                            }
                                        },
                                ) {
                                    Row(
                                        verticalAlignment = Alignment.CenterVertically,
                                        horizontalArrangement = Arrangement.Center,
                                        modifier = Modifier.fillMaxSize(),
                                    ) {
                                        Icon(
                                            imageVector = if (copiedText) Icons.Rounded.Check else Icons.Rounded.ContentCopy,
                                            contentDescription = null,
                                            tint = MiaoBlue,
                                            modifier = Modifier.size(18.dp),
                                        )
                                        Spacer(Modifier.width(6.dp))
                                        Text(
                                            text = if (copiedText) "已复制" else "复制全文",
                                            fontSize = 14.sp,
                                            fontWeight = FontWeight.SemiBold,
                                            color = MiaoBlue,
                                        )
                                    }
                                }
                            }
                            else -> {
                                Surface(
                                    shape = CircleShape,
                                    color = MiaoBlue.copy(alpha = 0.12f),
                                    modifier = Modifier
                                        .weight(1f)
                                        .height(44.dp)
                                        .clip(CircleShape)
                                        .clickable {
                                            val ok = openFileExternally(context, file)
                                            if (!ok) statusBanner = "未找到可打开此类型的应用，请先保存或分享" to true
                                        },
                                ) {
                                    Row(
                                        verticalAlignment = Alignment.CenterVertically,
                                        horizontalArrangement = Arrangement.Center,
                                        modifier = Modifier.fillMaxSize(),
                                    ) {
                                        Icon(Icons.Rounded.OpenInNew, contentDescription = null, tint = MiaoBlue, modifier = Modifier.size(18.dp))
                                        Spacer(Modifier.width(6.dp))
                                        Text("用其他应用打开", fontSize = 14.sp, fontWeight = FontWeight.SemiBold, color = MiaoBlue)
                                    }
                                }
                            }
                        }
                    }

                    Text(
                        text = "当前仅临时预览，点击上方按钮才会保存到手机本地",
                        fontSize = 11.sp,
                        color = palette.tertiaryText,
                    )
                }
            }
        }
    }
}

@Composable
private fun LazyPlainTextDocument(
    text: String,
    textColor: Color,
    modifier: Modifier = Modifier,
) {
    val palette = LocalMiaoPalette.current
    var chunks by remember(text) { mutableStateOf<List<String>?>(null) }
    LaunchedEffect(text) {
        chunks = withContext(Dispatchers.Default) {
            val lines = text.replace("\r\n", "\n").split('\n')
            val out = ArrayList<String>((lines.size / 30) + 1)
            val buf = StringBuilder()
            var count = 0
            for (rawLine in lines) {
                if (rawLine.length > 1800) {
                    if (buf.isNotEmpty()) {
                        out.add(buf.toString())
                        buf.clear()
                        count = 0
                    }
                    var start = 0
                    while (start < rawLine.length) {
                        val end = (start + 1800).coerceAtMost(rawLine.length)
                        out.add(rawLine.substring(start, end))
                        start = end
                    }
                    continue
                }
                if (count >= 30 || (buf.isNotEmpty() && buf.length + rawLine.length > 1800)) {
                    out.add(buf.toString())
                    buf.clear()
                    count = 0
                }
                if (buf.isNotEmpty()) buf.append('\n')
                buf.append(rawLine)
                count += 1
            }
            if (buf.isNotEmpty() || out.isEmpty()) out.add(buf.toString())
            out
        }
    }
    val items = chunks
    if (items == null) {
        Box(modifier = modifier.background(palette.cardBackground), contentAlignment = Alignment.Center) {
            CircularProgressIndicator(color = palette.accent)
        }
        return
    }
    LazyColumn(
        modifier = modifier.background(palette.cardBackground),
        contentPadding = PaddingValues(horizontal = 16.dp, vertical = 16.dp),
        verticalArrangement = Arrangement.spacedBy(2.dp),
    ) {
        itemsIndexed(items) { _, chunk ->
            SelectionContainer {
                Text(
                    text = chunk,
                    fontFamily = FontFamily.Monospace,
                    fontSize = 12.5.sp,
                    lineHeight = 19.sp,
                    color = textColor,
                    modifier = Modifier.fillMaxWidth(),
                )
            }
        }
    }
}

@Composable
private fun SvgPreviewBody(
    svgContent: String,
    isDark: Boolean,
) {
    val bgHex = if (isDark) "#181A1F" else "#FFFFFF"
    val pageHex = if (isDark) "#101216" else "#F4F5F7"
    val html = remember(svgContent, isDark) {
        buildString {
            append("<!DOCTYPE html><html><head><meta charset='utf-8'>")
            append("<meta name='viewport' content='width=device-width, initial-scale=1.0, maximum-scale=5.0, user-scalable=yes'>")
            append("<style>")
            append("html,body{margin:0;padding:16px;width:100%;min-height:100%;box-sizing:border-box;")
            append("background:").append(pageHex).append(";display:flex;align-items:center;justify-content:center;}")
            append(".stage{background:").append(bgHex).append(";border-radius:14px;padding:16px;box-shadow:0 2px 12px rgba(0,0,0,0.08);")
            append("max-width:100%;box-sizing:border-box;display:flex;align-items:center;justify-content:center;}")
            append("svg{max-width:100%;height:auto;display:block;}")
            append("</style></head><body><div class='stage'>")
            append(svgContent)
            append("</div></body></html>")
        }
    }
    AndroidView(
        factory = { ctx ->
            WebView(ctx).apply {
                settings.javaScriptEnabled = false
                settings.allowFileAccess = false
                settings.allowContentAccess = false
                settings.builtInZoomControls = true
                settings.displayZoomControls = false
                settings.useWideViewPort = true
                settings.loadWithOverviewMode = true
                setBackgroundColor(android.graphics.Color.TRANSPARENT)
                loadDataWithBaseURL(null, html, "text/html", "utf-8", null)
            }
        },
        update = { webView ->
            if (webView.tag != html) {
                webView.tag = html
                webView.loadDataWithBaseURL(null, html, "text/html", "utf-8", null)
            }
        },
        modifier = Modifier.fillMaxSize(),
    )
}

@Composable
private fun ZoomableImageViewer(bitmap: ImageBitmap, contentDescription: String) {
    var scale by remember { mutableFloatStateOf(1f) }
    var offset by remember { mutableStateOf(Offset.Zero) }
    Box(
        contentAlignment = Alignment.Center,
        modifier = Modifier
            .fillMaxSize()
            .pointerInput(Unit) {
                detectTransformGestures { _, pan, zoom, _ ->
                    val nextScale = (scale * zoom).coerceIn(1f, 5f)
                    scale = nextScale
                    offset = if (nextScale <= 1.01f) Offset.Zero else offset + pan
                }
            }
            .pointerInput(Unit) {
                detectTapGestures(
                    onDoubleTap = {
                        if (scale > 1.05f) {
                            scale = 1f
                            offset = Offset.Zero
                        } else {
                            scale = 2.5f
                        }
                    },
                )
            },
    ) {
        Image(
            bitmap = bitmap,
            contentDescription = contentDescription,
            contentScale = ContentScale.Fit,
            modifier = Modifier
                .fillMaxSize()
                .padding(12.dp)
                .graphicsLayer(
                    scaleX = scale,
                    scaleY = scale,
                    translationX = offset.x,
                    translationY = offset.y,
                ),
        )
    }
}

private class LazyPdfDocument(
    private val pfd: ParcelFileDescriptor,
    private val renderer: PdfRenderer,
    val pageCount: Int,
    val defaultAspectRatio: Float,
) {
    private val renderLock = Any()
    private var closed = false
    private val cache = object : LinkedHashMap<Int, ImageBitmap>(10, 0.75f, true) {
        override fun removeEldestEntry(eldest: MutableMap.MutableEntry<Int, ImageBitmap>?): Boolean =
            size > 8
    }

    fun getCached(index: Int): ImageBitmap? = synchronized(cache) { cache[index] }

    fun renderPage(index: Int, targetWidth: Int = 1080): ImageBitmap? {
        getCached(index)?.let { return it }
        val bmp = synchronized(renderLock) {
            if (closed || index < 0 || index >= pageCount) return null
            runCatching {
                renderer.openPage(index).use { page ->
                    val w = targetWidth.coerceIn(480, 1440)
                    val h = (w.toFloat() * page.height / page.width.coerceAtLeast(1))
                        .toInt()
                        .coerceIn(200, 3000)
                    val bitmap = Bitmap.createBitmap(w, h, Bitmap.Config.ARGB_8888)
                    bitmap.eraseColor(AndroidColor.WHITE)
                    page.render(bitmap, null, null, PdfRenderer.Page.RENDER_MODE_FOR_DISPLAY)
                    bitmap.asImageBitmap()
                }
            }.getOrNull()
        } ?: return null
        synchronized(cache) {
            if (!closed) cache[index] = bmp
        }
        return bmp
    }

    fun close() {
        synchronized(renderLock) {
            if (closed) return
            closed = true
            runCatching { renderer.close() }
            runCatching { pfd.close() }
        }
        synchronized(cache) { cache.clear() }
    }
}

@Composable
private fun PdfPreviewBody(file: File) {
    val palette = LocalMiaoPalette.current
    var document by remember(file.absolutePath) { mutableStateOf<LazyPdfDocument?>(null) }
    var loading by remember(file.absolutePath) { mutableStateOf(true) }
    var failed by remember(file.absolutePath) { mutableStateOf(false) }

    LaunchedEffect(file.absolutePath) {
        loading = true
        failed = false
        var opened: LazyPdfDocument? = null
        try {
            opened = withContext(Dispatchers.IO) {
                runCatching {
                    val pfd = ParcelFileDescriptor.open(file, ParcelFileDescriptor.MODE_READ_ONLY)
                    try {
                        val renderer = PdfRenderer(pfd)
                        val count = renderer.pageCount
                        if (count <= 0) {
                            renderer.close()
                            pfd.close()
                            null
                        } else {
                            val ratio = renderer.openPage(0).use { p0 ->
                                (p0.width.toFloat() / p0.height.coerceAtLeast(1).toFloat()).coerceIn(0.45f, 2.2f)
                            }
                            val doc = LazyPdfDocument(pfd, renderer, count, ratio)
                            // Eagerly render page 0 so first paint shows content immediately without blank flash.
                            doc.renderPage(0)
                            doc
                        }
                    } catch (t: Throwable) {
                        runCatching { pfd.close() }
                        throw t
                    }
                }.getOrNull()
            }
            loading = false
            if (opened == null) {
                failed = true
            } else {
                document = opened
                opened = null
            }
        } finally {
            // If cancelled while opening or before assigning to `document`, release native handles immediately.
            opened?.close()
        }
    }

    DisposableEffect(document) {
        val current = document
        onDispose { current?.close() }
    }

    when {
        loading -> Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
            CircularProgressIndicator(color = palette.accent)
        }
        failed || document == null -> Box(Modifier.fillMaxSize().padding(24.dp), contentAlignment = Alignment.Center) {
            Text("PDF 渲染失败，请点击下方「用其他应用打开」查看", color = palette.secondaryText, fontSize = 13.5.sp)
        }
        else -> {
            val doc = document!!
            LazyColumn(
                modifier = Modifier.fillMaxSize(),
                verticalArrangement = Arrangement.spacedBy(10.dp),
                contentPadding = androidx.compose.foundation.layout.PaddingValues(12.dp),
            ) {
                items(count = doc.pageCount, key = { it }) { idx ->
                    PdfPageCard(doc = doc, pageIndex = idx)
                }
            }
        }
    }
}

@Composable
private fun PdfPageCard(doc: LazyPdfDocument, pageIndex: Int) {
    val palette = LocalMiaoPalette.current
    var bitmap by remember(doc, pageIndex) { mutableStateOf(doc.getCached(pageIndex)) }

    LaunchedEffect(doc, pageIndex) {
        if (bitmap == null) {
            bitmap = withContext(Dispatchers.IO) { doc.renderPage(pageIndex) }
        }
    }

    Surface(
        shape = RoundedCornerShape(8.dp),
        color = Color.White,
        shadowElevation = 2.dp,
        modifier = Modifier.fillMaxWidth(),
    ) {
        val bmp = bitmap
        if (bmp != null) {
            Box(modifier = Modifier.fillMaxWidth()) {
                Image(
                    bitmap = bmp,
                    contentDescription = "第 ${pageIndex + 1} 页",
                    contentScale = ContentScale.FillWidth,
                    modifier = Modifier.fillMaxWidth(),
                )
                if (doc.pageCount > 1) {
                    Surface(
                        shape = RoundedCornerShape(6.dp),
                        color = Color(0x99000000),
                        modifier = Modifier
                            .align(Alignment.BottomEnd)
                            .padding(8.dp),
                    ) {
                        Text(
                            text = "${pageIndex + 1} / ${doc.pageCount}",
                            color = Color.White,
                            fontSize = 11.sp,
                            modifier = Modifier.padding(horizontal = 6.dp, vertical = 2.dp),
                        )
                    }
                }
            }
        } else {
            Box(
                contentAlignment = Alignment.Center,
                modifier = Modifier
                    .fillMaxWidth()
                    .aspectRatio(doc.defaultAspectRatio),
            ) {
                CircularProgressIndicator(
                    strokeWidth = 2.dp,
                    color = palette.accent,
                    modifier = Modifier.size(22.dp),
                )
            }
        }
    }
}

private fun fileProviderUri(context: Context, file: File): Uri =
    FileProvider.getUriForFile(context, "${context.packageName}.fileprovider", file)

fun shareFileWithSystem(context: Context, file: RemoteDownloadedFile) {
    runCatching {
        val uri = fileProviderUri(context, file.localFile)
        val intent = Intent(Intent.ACTION_SEND).apply {
            type = file.mimeType.ifBlank { "*/*" }
            putExtra(Intent.EXTRA_STREAM, uri)
            putExtra(Intent.EXTRA_SUBJECT, file.name)
            clipData = ClipData.newRawUri(file.name, uri)
            addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
        }
        context.startActivity(Intent.createChooser(intent, "分享 ${file.name}"))
    }
}

fun openFileExternally(context: Context, file: RemoteDownloadedFile): Boolean = runCatching {
    val uri = fileProviderUri(context, file.localFile)
    val intent = Intent(Intent.ACTION_VIEW).apply {
        setDataAndType(uri, file.mimeType.ifBlank { "*/*" })
        addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_ACTIVITY_NEW_TASK)
    }
    context.startActivity(Intent.createChooser(intent, "打开 ${file.name}"))
    true
}.getOrDefault(false)

fun saveFileToDownloads(context: Context, file: RemoteDownloadedFile): String? = runCatching {
    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
        val values = ContentValues().apply {
            put(MediaStore.Downloads.DISPLAY_NAME, file.name)
            put(MediaStore.Downloads.MIME_TYPE, file.mimeType.ifBlank { "application/octet-stream" })
            put(MediaStore.Downloads.RELATIVE_PATH, "${Environment.DIRECTORY_DOWNLOADS}/miao")
            put(MediaStore.Downloads.IS_PENDING, 1)
        }
        val resolver = context.contentResolver
        val uri = resolver.insert(MediaStore.Downloads.EXTERNAL_CONTENT_URI, values) ?: return@runCatching null
        resolver.openOutputStream(uri)?.use { out ->
            file.localFile.inputStream().use { inp -> inp.copyTo(out) }
        } ?: return@runCatching null
        values.clear()
        values.put(MediaStore.Downloads.IS_PENDING, 0)
        resolver.update(uri, values, null, null)
        "Downloads/miao/${file.name}"
    } else {
        @Suppress("DEPRECATION")
        val dir = File(Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_DOWNLOADS), "miao")
        dir.mkdirs()
        val dst = File(dir, file.name)
        file.localFile.copyTo(dst, overwrite = true)
        dst.absolutePath
    }
}.getOrNull()

fun saveMediaToGallery(context: Context, file: RemoteDownloadedFile): Boolean = runCatching {
    val isVideo = file.isVideo
    val collection = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
        if (isVideo) MediaStore.Video.Media.getContentUri(MediaStore.VOLUME_EXTERNAL_PRIMARY)
        else MediaStore.Images.Media.getContentUri(MediaStore.VOLUME_EXTERNAL_PRIMARY)
    } else {
        if (isVideo) MediaStore.Video.Media.EXTERNAL_CONTENT_URI else MediaStore.Images.Media.EXTERNAL_CONTENT_URI
    }
    val values = ContentValues().apply {
        put(MediaStore.MediaColumns.DISPLAY_NAME, file.name)
        put(MediaStore.MediaColumns.MIME_TYPE, file.mimeType.ifBlank { if (isVideo) "video/mp4" else "image/png" })
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            put(
                MediaStore.MediaColumns.RELATIVE_PATH,
                if (isVideo) "${Environment.DIRECTORY_MOVIES}/miao" else "${Environment.DIRECTORY_PICTURES}/miao",
            )
            put(MediaStore.MediaColumns.IS_PENDING, 1)
        }
    }
    val resolver = context.contentResolver
    val uri = resolver.insert(collection, values) ?: return@runCatching false
    resolver.openOutputStream(uri)?.use { out ->
        file.localFile.inputStream().use { inp -> inp.copyTo(out) }
    } ?: return@runCatching false
    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
        values.clear()
        values.put(MediaStore.MediaColumns.IS_PENDING, 0)
        resolver.update(uri, values, null, null)
    }
    true
}.getOrDefault(false)

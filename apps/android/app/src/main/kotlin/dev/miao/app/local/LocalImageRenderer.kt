package dev.miao.app.local

import android.content.Context
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.Canvas
import android.graphics.Color
import android.view.View
import android.webkit.WebView
import android.webkit.WebViewClient
import java.io.ByteArrayOutputStream
import java.util.Base64
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeout

object LocalImageRenderer {
    fun encodeBase64(bytes: ByteArray): String =
        Base64.getEncoder().encodeToString(bytes)

    fun decodeBase64OrNull(raw: String): ByteArray? {
        val cleaned = raw.trim()
        if (cleaned.isEmpty()) return null
        val noPrefix = if (cleaned.startsWith("data:", ignoreCase = true)) {
            cleaned.substringAfter("base64,", "")
        } else {
            cleaned
        }.replace("\s+".toRegex(), "")
        if (noPrefix.isEmpty()) return null
        return runCatching { Base64.getDecoder().decode(noPrefix) }.getOrNull()
            ?: runCatching { Base64.getUrlDecoder().decode(noPrefix) }.getOrNull()
    }

    fun decodeSampledBitmap(bytes: ByteArray, maxEdge: Int): Bitmap? {
        if (bytes.isEmpty() || bytes.size > 16 * 1024 * 1024) return null
        val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
        BitmapFactory.decodeByteArray(bytes, 0, bytes.size, bounds)
        if (bounds.outWidth <= 0 || bounds.outHeight <= 0) return null
        val largest = maxOf(bounds.outWidth, bounds.outHeight)
        var sample = 1
        while (largest / (sample * 2) >= maxEdge) {
            sample *= 2
        }
        val opts = BitmapFactory.Options().apply { inSampleSize = sample }
        return runCatching { BitmapFactory.decodeByteArray(bytes, 0, bytes.size, opts) }.getOrNull()
    }

    fun encodeInlinePreviewBase64(imageBytes: ByteArray, maxEdge: Int = 1024, quality: Int = 82): String? {
        val bitmap = decodeSampledBitmap(imageBytes, maxEdge) ?: return null
        return runCatching { LocalImages.encodeBitmap(bitmap, maxEdge = maxEdge, quality = quality) }.getOrNull()
    }

    /**
     * Renders self-contained SVG or HTML/CSS markup into a real PNG byte array using an offscreen
     * sandboxed WebView (JavaScript and file access disabled).
     */
    suspend fun renderToPng(
        context: Context,
        svg: String?,
        html: String?,
        width: Int = 1024,
        height: Int = 1024,
        background: String = "#FFFFFF",
    ): ByteArray {
        val safeW = width.coerceIn(256, 2048)
        val safeH = height.coerceIn(256, 2048)
        val safeBg = background.trim().ifEmpty { "#FFFFFF" }
        val bodyMarkup = when {
            !svg.isNullOrBlank() -> svg.trim()
            !html.isNullOrBlank() -> html.trim()
            else -> throw LocalAgentException("请提供 svg 或 html 内容用于渲染图片")
        }
        val isFullHtmlDoc = bodyMarkup.startsWith("<!DOCTYPE", ignoreCase = true) ||
            bodyMarkup.startsWith("<html", ignoreCase = true)
        val document = if (isFullHtmlDoc) {
            bodyMarkup
        } else {
            buildString {
                append("<!DOCTYPE html><html><head><meta charset="utf-8">")
                append("<style>")
                append("*{box-sizing:border-box;}")
                append("html,body{margin:0;padding:0;width:").append(safeW).append("px;height:").append(safeH)
                append("px;overflow:hidden;background:").append(safeBg).append(";")
                append("display:flex;align-items:center;justify-content:center;")
                append("font-family:-apple-system,BlinkMacSystemFont,'Noto Sans CJK SC','PingFang SC',sans-serif;}")
                append("svg{max-width:100%;max-height:100%;width:100%;height:100%;display:block;}")
                append("</style></head><body>")
                append(bodyMarkup)
                append("</body></html>")
            }
        }

        val bitmap = withTimeout(15_000L) {
            withContext(Dispatchers.Main) {
                val webView = WebView(context)
                val loaded = CompletableDeferred<Unit>()
                try {
                    webView.setLayerType(View.LAYER_TYPE_SOFTWARE, null)
                    webView.settings.javaScriptEnabled = false
                    webView.settings.allowFileAccess = false
                    webView.settings.allowContentAccess = false
                    webView.settings.useWideViewPort = true
                    webView.settings.loadWithOverviewMode = false
                    webView.setInitialScale(100)
                    webView.setBackgroundColor(
                        if (safeBg.equals("transparent", ignoreCase = true)) Color.TRANSPARENT else Color.WHITE,
                    )
                    webView.webViewClient = object : WebViewClient() {
                        override fun onPageFinished(view: WebView?, url: String?) {
                            loaded.complete(Unit)
                        }
                    }
                    val wSpec = View.MeasureSpec.makeMeasureSpec(safeW, View.MeasureSpec.EXACTLY)
                    val hSpec = View.MeasureSpec.makeMeasureSpec(safeH, View.MeasureSpec.EXACTLY)
                    webView.measure(wSpec, hSpec)
                    webView.layout(0, 0, safeW, safeH)
                    webView.loadDataWithBaseURL(null, document, "text/html", "utf-8", null)
                    loaded.await()
                    // Allow one layout/paint pass after DOM load so vector/CSS paint settles cleanly.
                    delay(220L)
                    webView.measure(wSpec, hSpec)
                    webView.layout(0, 0, safeW, safeH)
                    val bmp = Bitmap.createBitmap(safeW, safeH, Bitmap.Config.ARGB_8888)
                    val canvas = Canvas(bmp)
                    if (!safeBg.equals("transparent", ignoreCase = true)) {
                        runCatching { canvas.drawColor(Color.parseColor(safeBg)) }.onFailure {
                            canvas.drawColor(Color.WHITE)
                        }
                    }
                    webView.draw(canvas)
                    bmp
                } finally {
                    runCatching {
                        webView.stopLoading()
                        webView.loadUrl("about:blank")
                        webView.destroy()
                    }
                }
            }
        }

        return withContext(Dispatchers.IO) {
            try {
                val out = ByteArrayOutputStream()
                bitmap.compress(Bitmap.CompressFormat.PNG, 100, out)
                out.toByteArray()
            } finally {
                bitmap.recycle()
            }
        }
    }
}

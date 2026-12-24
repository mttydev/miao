package dev.miao.app.local

import android.content.Context
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.media.MediaMetadataRetriever
import android.net.Uri
import android.provider.OpenableColumns
import android.util.Base64
import java.io.ByteArrayOutputStream
import java.io.File
import java.util.Locale
import java.util.UUID
import java.util.zip.ZipFile

/**
 * Local attachment preparation for on-device chat:
 * - Adaptive JPEG encoding for up to [MAX_ATTACHMENTS] images/videos/files
 * - Video keyframe extraction via [MediaMetadataRetriever]
 * - Workspace upload persistence under `uploads/`
 * - Text extraction from plain text, code, DOCX, XLSX, and PPTX documents
 */
object LocalImages {
    const val MAX_EDGE = 1024
    const val COMPACT_EDGE = 768
    const val MAX_IMAGES = 20
    const val MAX_ATTACHMENTS = 20
    const val MAX_ATTACHMENT_CONTEXT_CHARS = 48_000
    private const val MAX_FILE_BYTES = 50L * 1024L * 1024L

    fun encode(
        context: Context,
        uri: Uri,
        maxEdge: Int = MAX_EDGE,
        quality: Int = 70,
    ): String? {
        val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
        context.contentResolver.openInputStream(uri)?.use { BitmapFactory.decodeStream(it, null, bounds) } ?: return null
        if (bounds.outWidth <= 0 || bounds.outHeight <= 0) return null
        val options = BitmapFactory.Options().apply {
            inSampleSize = sampleSize(bounds.outWidth, bounds.outHeight, maxEdge)
        }
        val decoded = context.contentResolver.openInputStream(uri)?.use { BitmapFactory.decodeStream(it, null, options) }
            ?: return null
        return encodeBitmap(decoded, maxEdge, quality)
    }

    fun encodeBitmap(bitmap: Bitmap, maxEdge: Int = MAX_EDGE, quality: Int = 70): String {
        val scaled = scale(bitmap, maxEdge)
        if (scaled !== bitmap) bitmap.recycle()
        return try {
            val output = ByteArrayOutputStream()
            scaled.compress(Bitmap.CompressFormat.JPEG, quality, output)
            Base64.encodeToString(output.toByteArray(), Base64.NO_WRAP)
        } finally {
            scaled.recycle()
        }
    }

    fun decode(base64: String): Bitmap? {
        val bytes = try {
            Base64.decode(base64, Base64.NO_WRAP)
        } catch (_: IllegalArgumentException) {
            return null
        }
        if (bytes.isEmpty() || bytes.size > 4 * 1024 * 1024) return null
        return BitmapFactory.decodeByteArray(bytes, 0, bytes.size)
    }

    fun queryDisplayName(context: Context, uri: Uri, fallback: String = "attachment"): String {
        runCatching {
            context.contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use { cursor ->
                if (cursor.moveToFirst()) {
                    val idx = cursor.getColumnIndex(OpenableColumns.DISPLAY_NAME)
                    if (idx >= 0) {
                        val name = cursor.getString(idx)?.trim()
                        if (!name.isNullOrEmpty()) return sanitizeFileName(name)
                    }
                }
            }
        }
        val seg = uri.lastPathSegment?.substringAfterLast('/')?.trim()
        return if (!seg.isNullOrEmpty()) sanitizeFileName(seg) else fallback
    }

    fun isVideoUri(context: Context, uri: Uri, displayName: String): Boolean {
        val mime = runCatching { context.contentResolver.getType(uri) }.getOrNull().orEmpty().lowercase(Locale.ROOT)
        if (mime.startsWith("video/")) return true
        val ext = displayName.substringAfterLast('.', "").lowercase(Locale.ROOT)
        return ext in setOf("mp4", "mov", "m4v", "webm", "mkv", "avi", "3gp")
    }

    fun isImageUri(context: Context, uri: Uri, displayName: String): Boolean {
        val mime = runCatching { context.contentResolver.getType(uri) }.getOrNull().orEmpty().lowercase(Locale.ROOT)
        if (mime.startsWith("image/")) return true
        val ext = displayName.substringAfterLast('.', "").lowercase(Locale.ROOT)
        return ext in setOf("jpg", "jpeg", "png", "webp", "gif", "heic", "heif", "bmp")
    }

    /**
     * Prepare a user-selected visual media or document URI into a [LocalDraftAttachment].
     * Videos and non-image files are also copied into `workspace/uploads/` so tools and
     * preview cards can access them directly.
     */
    fun prepareAttachment(
        context: Context,
        uri: Uri,
        workspace: File,
        compactImage: Boolean = false,
    ): LocalDraftAttachment? {
        val name = queryDisplayName(context, uri)
        if (isImageUri(context, uri, name)) {
            val edge = if (compactImage) COMPACT_EDGE else MAX_EDGE
            val quality = if (compactImage) 65 else 70
            val b64 = encode(context, uri, maxEdge = edge, quality = quality) ?: return null
            // Persist full-resolution copy under uploads/ so create_pdf / create_zip / rename_file can use it directly.
            val saved = copyUriToWorkspaceUpload(context, uri, workspace, name)
            return LocalDraftAttachment(
                kind = LocalDraftAttachment.Kind.Image,
                name = saved?.third ?: name,
                imageBase64 = b64,
                workspacePath = saved?.second,
                sizeBytes = saved?.first?.length() ?: ((b64.length * 3L) / 4L),
            )
        }
        if (isVideoUri(context, uri, name)) {
            val saved = copyUriToWorkspaceUpload(context, uri, workspace, name) ?: return null
            val frames = extractVideoKeyframes(context, uri, maxFrames = 6)
            return LocalDraftAttachment(
                kind = LocalDraftAttachment.Kind.Video,
                name = saved.third,
                imageBase64 = frames.firstOrNull(),
                modelImages = frames,
                workspacePath = saved.second,
                sizeBytes = saved.first.length(),
            )
        }
        val saved = copyUriToWorkspaceUpload(context, uri, workspace, name) ?: return null
        val extracted = extractDocumentText(saved.first, maxChars = 24_000)
        val ext = saved.first.extension.lowercase(Locale.ROOT)
        val pdfVisualPages = if (ext == "pdf") {
            val pageCount = LocalDocumentBuilder.getPdfPageCount(saved.first)
            val rawLen = extracted?.length ?: 0
            if (pageCount > 0 && rawLen < maxOf(30, minOf(pageCount, 4) * 15)) {
                LocalDocumentBuilder.renderPdfPagesToBase64Jpegs(saved.first, maxPages = minOf(pageCount, 3), maxEdge = MAX_EDGE)
            } else {
                emptyList()
            }
        } else {
            emptyList()
        }
        return LocalDraftAttachment(
            kind = LocalDraftAttachment.Kind.File,
            name = saved.third,
            modelImages = pdfVisualPages,
            workspacePath = saved.second,
            extractedText = extracted,
            sizeBytes = saved.first.length(),
        )
    }

    fun extractVideoKeyframes(context: Context, uri: Uri, maxFrames: Int = 6): List<String> {
        val retriever = MediaMetadataRetriever()
        return try {
            retriever.setDataSource(context, uri)
            val durationMs = retriever.extractMetadata(MediaMetadataRetriever.METADATA_KEY_DURATION)?.toLongOrNull() ?: 0L
            val frameCount = when {
                durationMs <= 0L -> 1
                durationMs < 4_000L -> 2
                durationMs < 15_000L -> 4
                else -> maxFrames.coerceIn(1, 6)
            }
            val result = mutableListOf<String>()
            for (i in 0 until frameCount) {
                val fraction = if (frameCount == 1) 0.1 else (i.toDouble() + 0.5) / frameCount.toDouble()
                val timeUs = (durationMs * 1000L * fraction).toLong().coerceAtLeast(0L)
                val frame = runCatching {
                    retriever.getFrameAtTime(timeUs, MediaMetadataRetriever.OPTION_CLOSEST_SYNC)
                }.getOrNull() ?: continue
                result += encodeBitmap(frame, maxEdge = COMPACT_EDGE, quality = 65)
            }
            result
        } catch (_: Throwable) {
            emptyList()
        } finally {
            runCatching { retriever.release() }
        }
    }

    fun copyUriToWorkspaceUpload(
        context: Context,
        uri: Uri,
        workspace: File,
        displayName: String,
    ): Triple<File, String, String>? {
        val uploadsDir = File(workspace, "uploads")
        uploadsDir.mkdirs()
        val safeName = sanitizeFileName(displayName)
        val stem = safeName.substringBeforeLast('.', safeName)
        val ext = safeName.substringAfterLast('.', "")
        val suffix = UUID.randomUUID().toString().take(6)
        val uniqueName = if (ext.isNotEmpty()) "${stem}_$suffix.$ext" else "${stem}_$suffix"
        val target = File(uploadsDir, uniqueName)
        val ok = runCatching {
            context.contentResolver.openInputStream(uri)?.use { input ->
                target.outputStream().use { output ->
                    val buf = ByteArray(16 * 1024)
                    var total = 0L
                    while (true) {
                        val read = input.read(buf)
                        if (read <= 0) break
                        total += read
                        if (total > MAX_FILE_BYTES) return@runCatching false
                        output.write(buf, 0, read)
                    }
                }
                true
            } ?: false
        }.getOrDefault(false)
        if (!ok) {
            target.delete()
            return null
        }
        return Triple(target, "uploads/$uniqueName", safeName)
    }

    fun extractDocumentText(file: File, maxChars: Int = 24_000): String? {
        if (!file.isFile || file.length() == 0L) return null
        val ext = file.extension.lowercase(Locale.ROOT)
        return when (ext) {
            "txt", "md", "markdown", "json", "yaml", "yml", "toml", "xml", "html", "htm",
            "csv", "tsv", "log", "ini", "conf", "env", "sql", "sh", "bash", "zsh", "ps1",
            "kt", "kts", "java", "swift", "py", "js", "ts", "tsx", "jsx", "rs", "go",
            "c", "h", "cpp", "hpp", "cs", "rb", "php", "css", "scss", "gradle", "properties",
            -> runCatching {
                val limit = minOf(file.length(), 200_000L).toInt()
                val out = ByteArrayOutputStream(limit)
                file.inputStream().use { input ->
                    val buf = ByteArray(8192)
                    var remaining = limit
                    while (remaining > 0) {
                        val read = input.read(buf, 0, minOf(buf.size, remaining))
                        if (read <= 0) break
                        out.write(buf, 0, read)
                        remaining -= read
                    }
                }
                String(out.toByteArray(), Charsets.UTF_8).trim().take(maxChars).takeIf { it.isNotEmpty() }
            }.getOrNull()
            "docx" -> extractDocxText(file, maxChars)
            "xlsx" -> extractXlsxText(file, maxChars)
            "pptx" -> extractPptxText(file, maxChars)
            "pdf" -> LocalDocumentBuilder.extractPdfText(file, maxChars)
            else -> null
        }
    }

    private fun extractDocxText(file: File, maxChars: Int): String? = runCatching {
        ZipFile(file).use { zip ->
            val entry = zip.getEntry("word/document.xml") ?: return null
            val xml = zip.getInputStream(entry).bufferedReader(Charsets.UTF_8).readText()
            val text = xml
                .replace(Regex("</w:p>"), "\n")
                .replace(Regex("</w:tr>"), "\n")
                .replace(Regex("</w:tc>"), "\t")
                .replace(Regex("<[^>]+>"), "")
            decodeXmlEntities(text).replace(Regex("\n{3,}"), "\n\n").trim().take(maxChars).takeIf { it.isNotEmpty() }
        }
    }.getOrNull()

    private fun extractXlsxText(file: File, maxChars: Int): String? = runCatching {
        ZipFile(file).use { zip ->
            val sharedStrings = mutableListOf<String>()
            zip.getEntry("xl/sharedStrings.xml")?.let { entry ->
                val xml = zip.getInputStream(entry).bufferedReader(Charsets.UTF_8).readText()
                Regex("<si\\b[^>]*>([\\s\\S]*?)</si>").findAll(xml).forEach { m ->
                    val stripped = m.groupValues[1].replace(Regex("<[^>]+>"), "")
                    sharedStrings += decodeXmlEntities(stripped)
                }
            }
            val sb = StringBuilder()
            val sheets = zip.entries().asSequence()
                .filter { it.name.startsWith("xl/worksheets/sheet") && it.name.endsWith(".xml") }
                .sortedBy { it.name }
                .toList()
            for ((idx, sheet) in sheets.withIndex()) {
                if (sb.length >= maxChars) break
                sb.append("## Sheet ${idx + 1}\n")
                val xml = zip.getInputStream(sheet).bufferedReader(Charsets.UTF_8).readText()
                Regex("<row\\b[^>]*>([\\s\\S]*?)</row>").findAll(xml).forEach { rowMatch ->
                    if (sb.length >= maxChars) return@forEach
                    val cells = mutableListOf<String>()
                    Regex("<c\\b([^>]*)>([\\s\\S]*?)</c>").findAll(rowMatch.groupValues[1]).forEach { cell ->
                        val attrs = cell.groupValues[1]
                        val inner = cell.groupValues[2]
                        val isShared = attrs.contains("t=\"s\"")
                        val v = Regex("<v>([\\s\\S]*?)</v>").find(inner)?.groupValues?.get(1)
                            ?: Regex("<t[^>]*>([\\s\\S]*?)</t>").find(inner)?.groupValues?.get(1)
                            ?: ""
                        val resolved = if (isShared) {
                            v.trim().toIntOrNull()?.let { sharedStrings.getOrNull(it) }.orEmpty()
                        } else {
                            decodeXmlEntities(v)
                        }
                        cells += resolved.replace('\n', ' ').trim()
                    }
                    if (cells.any { it.isNotEmpty() }) {
                        sb.append(cells.joinToString("\t")).append('\n')
                    }
                }
                sb.append('\n')
            }
            sb.toString().trim().take(maxChars).takeIf { it.isNotEmpty() }
        }
    }.getOrNull()

    private fun extractPptxText(file: File, maxChars: Int): String? = runCatching {
        ZipFile(file).use { zip ->
            val slides = zip.entries().asSequence()
                .filter { Regex("^ppt/slides/slide\\d+\\.xml$").matches(it.name) }
                .sortedBy {
                    Regex("slide(\\d+)\\.xml$").find(it.name)?.groupValues?.get(1)?.toIntOrNull() ?: 0
                }
                .toList()
            val sb = StringBuilder()
            for ((idx, slide) in slides.withIndex()) {
                if (sb.length >= maxChars) break
                val xml = zip.getInputStream(slide).bufferedReader(Charsets.UTF_8).readText()
                val text = xml
                    .replace(Regex("</a:p>"), "\n")
                    .replace(Regex("<[^>]+>"), "")
                val clean = decodeXmlEntities(text).replace(Regex("\n{2,}"), "\n").trim()
                if (clean.isNotEmpty()) {
                    sb.append("## Slide ${idx + 1}\n").append(clean).append("\n\n")
                }
            }
            sb.toString().trim().take(maxChars).takeIf { it.isNotEmpty() }
        }
    }.getOrNull()

    private fun decodeXmlEntities(raw: String): String = raw
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&#10;", "\n")
        .replace("&#13;", "")

    private fun sanitizeFileName(raw: String): String {
        val clean = raw.replace(Regex("[/\\\\:*?\"<>|\\r\\n]+"), "_").trim()
        return clean.ifEmpty { "attachment" }.take(120)
    }

    private fun sampleSize(width: Int, height: Int, maxEdge: Int): Int {
        var sample = 1
        while (width / (sample * 2) >= maxEdge && height / (sample * 2) >= maxEdge) sample *= 2
        return sample
    }

    private fun scale(bitmap: Bitmap, maxEdge: Int): Bitmap {
        val longest = maxOf(bitmap.width, bitmap.height)
        if (longest <= maxEdge) return bitmap
        val ratio = maxEdge.toFloat() / longest
        val width = (bitmap.width * ratio).toInt().coerceAtLeast(1)
        val height = (bitmap.height * ratio).toInt().coerceAtLeast(1)
        return Bitmap.createScaledBitmap(bitmap, width, height, true)
    }
}

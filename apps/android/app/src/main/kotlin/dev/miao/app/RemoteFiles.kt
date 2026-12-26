package dev.miao.app

import android.webkit.MimeTypeMap
import java.io.File
import java.net.URI
import java.net.URLDecoder
import java.util.Locale

data class RemoteFileMetadata(
    val path: String,
    val name: String,
    val size: Long,
    val mimeType: String,
    val mtimeMs: Long? = null,
)

sealed class RemoteFileProbeResult {
    data class Found(val metadata: RemoteFileMetadata) : RemoteFileProbeResult()
    data object Missing : RemoteFileProbeResult()
    data object Unavailable : RemoteFileProbeResult()
}

data class RemoteDownloadedFile(
    val remotePath: String,
    val localFile: File,
    val name: String,
    val size: Long,
    val mimeType: String,
) {
    val extension: String
        get() = name.substringAfterLast('.', "").lowercase(Locale.ROOT)

    val isSvg: Boolean
        get() = extension == "svg" || mimeType.lowercase(Locale.ROOT).startsWith("image/svg")

    val isImage: Boolean
        get() = !isSvg && (
            mimeType.lowercase(Locale.ROOT).startsWith("image/") ||
                extension in setOf("png", "jpg", "jpeg", "webp", "gif", "heic", "heif", "bmp")
            )

    val isVideo: Boolean
        get() = mimeType.lowercase(Locale.ROOT).startsWith("video/") ||
            extension in setOf("mp4", "mov", "webm", "m4v", "mkv")

    val isPdf: Boolean
        get() = extension == "pdf" || mimeType.equals("application/pdf", ignoreCase = true)

    val isMarkdown: Boolean
        get() = extension == "md" || extension == "markdown"

    val isPlainTextOrCode: Boolean
        get() = extension in plainTextCodeExtensions || mimeType.lowercase(Locale.ROOT).startsWith("text/")
}

data class RemoteFileReference(
    val path: String,
    val label: String,
    val explicit: Boolean,
)

private val plainTextCodeExtensions: Set<String> = setOf(
    "txt", "json", "swift", "ts", "tsx", "js", "jsx", "py", "rs", "go",
    "sh", "yaml", "yml", "xml", "csv", "log", "html", "htm", "css", "sql",
    "toml", "ini", "conf", "env", "c", "h", "cpp", "hpp", "java", "kt", "kts",
    "gradle", "properties", "md", "markdown",
)

private val remoteCardDeliverableExtensions: Set<String> = setOf(
    "pdf", "png", "jpg", "jpeg", "webp", "gif", "heic", "svg",
    "mp4", "mov", "webm", "mp3", "m4a", "wav",
    "zip", "tar", "gz", "tgz",
    "doc", "docx", "xls", "xlsx", "ppt", "pptx", "csv",
    "md", "markdown", "txt", "html", "htm", "epub",
)

private val sentImageExtensions: Set<String> = setOf(
    "png", "jpg", "jpeg", "webp", "gif", "heic", "heif",
)

private val lineAnchorRegex = Regex("#L\\d+(?:-L?\\d+)?$")
private val windowsDriveRegex = Regex("^[A-Za-z]:[\\\\/]")
private val explicitFileTagRegex = Regex("\\[(?:文件|file|附件已保存到电脑|attachment)[:：]\\s*([^\\]]+)\\]", RegexOption.IGNORE_CASE)

fun encodeStandardBase64(bytes: ByteArray): String =
    java.util.Base64.getEncoder().encodeToString(bytes)

fun decodeStandardBase64OrNull(value: String): ByteArray? {
    val trimmed = value.trim()
    if (trimmed.isEmpty()) return ByteArray(0)
    val normalized = trimmed
        .replace("\r", "")
        .replace("\n", "")
        .replace('-', '+')
        .replace('_', '/')
    val padded = when (normalized.length % 4) {
        0 -> normalized
        2 -> "$normalized=="
        3 -> "$normalized="
        else -> return null
    }
    return runCatching { java.util.Base64.getDecoder().decode(padded) }.getOrNull()
}

/**
 * Parses a CommonMark inline link destination starting at `openParenIndex` (where `text[openParenIndex] == '('`).
 * Supports both angle-bracketed destinations `[label](<url with (parens) and spaces>)` and
 * balanced-parentheses destinations `[label](url(1).pdf)`.
 * Returns `(destination, closeParenIndex)` or `null` if unterminated.
 */
fun findMarkdownLinkDestination(text: String, openParenIndex: Int): Pair<String, Int>? {
    val n = text.length
    if (openParenIndex < 0 || openParenIndex >= n || text[openParenIndex] != '(') return null
    var start = openParenIndex + 1
    while (start < n && (text[start] == ' ' || text[start] == '\t')) start += 1
    if (start >= n || text[start] == '\n') return null

    if (text[start] == '<') {
        var j = start + 1
        while (j < n) {
            val ch = text[j]
            if (ch == '\n' || ch == '<') return null
            if (ch == '>') {
                val dest = text.substring(start + 1, j).trim()
                var k = j + 1
                while (k < n && (text[k] == ' ' || text[k] == '\t')) k += 1
                if (k < n && text[k] == ')') {
                    return if (dest.isNotEmpty()) dest to k else null
                }
                return null
            }
            j += 1
        }
        return null
    }

    var depth = 0
    var j = start
    while (j < n) {
        val ch = text[j]
        when (ch) {
            '\n' -> return null
            '(' -> depth += 1
            ')' -> {
                if (depth == 0) {
                    val dest = text.substring(start, j).trim()
                    return if (dest.isNotEmpty()) dest to j else null
                }
                depth -= 1
            }
        }
        j += 1
    }
    return null
}
private val standaloneDeliverablePathRegex = Regex(
    "(?:^|[\\s`('\":：])((?:/(?:Users|home|tmp|var|opt|mnt|Volumes|etc)/|~/|[A-Za-z]:\\\\)[^\\s`'\")\\]<>]+?\\.(?:pdf|png|jpe?g|webp|gif|heic|svg|mp4|mov|webm|mp3|m4a|wav|zip|tar|gz|tgz|docx?|xlsx?|pptx?|csv|md|markdown|txt|html?|epub))(?=$|[\\s`'\")\\]<>,，。；;])",
    RegexOption.IGNORE_CASE,
)
private val sentAttachmentTagRegex = Regex("\\[(?:附件已保存到电脑|attachment)[:：]\\s*([^\\]]+)\\]", RegexOption.IGNORE_CASE)
private val stripSentAttachmentTagRegex = Regex("[ \\t]*\\[(?:附件已保存到电脑|attachment)[:：]\\s*[^\\]]+\\][ \\t]*", RegexOption.IGNORE_CASE)

fun isSentImageFilePath(path: String): Boolean {
    val ext = pathLastComponent(path).substringAfterLast('.', "").lowercase(Locale.ROOT)
    return ext in sentImageExtensions
}

fun pathLastComponent(path: String): String {
    val normalized = path.replace('\\', '/').trimEnd('/')
    return normalized.substringAfterLast('/', normalized)
}

fun parseFileUrlToRemotePath(rawUrl: String): String {
    var cleaned = rawUrl.trim()
    if (cleaned.startsWith("<") && cleaned.endsWith(">") && cleaned.length > 2) {
        cleaned = cleaned.substring(1, cleaned.length - 1).trim()
    }
    if (!cleaned.startsWith("file://", ignoreCase = true)) return cleaned
    val noAnchor = cleaned.replace(lineAnchorRegex, "")
    val parsed = runCatching {
        val uri = URI(noAnchor)
        var p = uri.path ?: ""
        // Normalize Windows drive URI like file:///C:/Users/... -> C:/Users/...
        if (p.length >= 3 && p[0] == '/' && p[1].isLetter() && p[2] == ':') {
            p = p.substring(1)
        }
        p
    }.getOrNull()
    if (!parsed.isNullOrEmpty()) return parsed
    val raw = noAnchor.drop("file://".length)
    val decoded = runCatching { URLDecoder.decode(raw.replace("+", "%2B"), "UTF-8") }.getOrDefault(raw)
    return if (decoded.length >= 3 && decoded[0] == '/' && decoded[1].isLetter() && decoded[2] == ':') {
        decoded.substring(1)
    } else {
        decoded
    }
}

fun extractRemoteFileReferences(text: String): List<RemoteFileReference> {
    if (text.isEmpty()) return emptyList()
    val seen = LinkedHashSet<String>()
    val results = mutableListOf<RemoteFileReference>()

    fun isStandaloneMatch(range: IntRange): Boolean {
        val lineStart = text.lastIndexOf('\n', (range.first - 1).coerceAtLeast(0)).let { if (it < 0) 0 else it + 1 }
        val lineEnd = text.indexOf('\n', range.last + 1).let { if (it < 0) text.length else it }
        val line = text.substring(lineStart, lineEnd)
        val matched = text.substring(range)
        val stripped = line.replace(matched, "").trim { ch ->
            ch.isWhitespace() || ch in "-*•·:：()（）`"
        }
        return stripped.isEmpty()
    }

    fun appendIfValid(
        rawPath: String,
        label: String?,
        explicit: Boolean,
        standaloneLine: Boolean,
        allowSourceCode: Boolean,
    ) {
        if (results.size >= 8) return
        var cleaned = rawPath.trim().trim { ch -> ch in "`\"'()<>[]，。；、" }
        val hasLineAnchor = lineAnchorRegex.containsMatchIn(cleaned)
        if (hasLineAnchor && !allowSourceCode) {
            return
        }
        if (cleaned.startsWith("file://", ignoreCase = true)) {
            cleaned = parseFileUrlToRemotePath(cleaned)
        }
        cleaned = cleaned.replace(lineAnchorRegex, "")
        if (cleaned.isEmpty()) return
        val isAbsolute = cleaned.startsWith("/") || cleaned.startsWith("~/") || windowsDriveRegex.containsMatchIn(cleaned)
        if (!isAbsolute) return

        val fileName = pathLastComponent(cleaned)
        if (!fileName.contains('.') || fileName.endsWith('.') || fileName.length < 3) return
        val ext = fileName.substringAfterLast('.', "").lowercase(Locale.ROOT)
        val isDeliverable = ext in remoteCardDeliverableExtensions
        if (!allowSourceCode && !isDeliverable && !standaloneLine) {
            return
        }
        if (!seen.add(cleaned)) return
        val displayLabel = label?.trim()?.takeIf { it.isNotEmpty() } ?: fileName
        results += RemoteFileReference(path = cleaned, label = displayLabel, explicit = explicit)
    }

    // 1. Markdown file:// links (supports <file://...> and balanced parentheses in filenames)
    var scan = 0
    while (scan < text.length) {
        val openBracket = text.indexOf('[', scan)
        if (openBracket < 0) break
        val closeBracket = text.indexOf(']', openBracket + 1)
        if (closeBracket <= openBracket + 1 || closeBracket - openBracket > 200) {
            scan = openBracket + 1
            continue
        }
        if (closeBracket + 1 < text.length && text[closeBracket + 1] == '(') {
            val parsedDest = findMarkdownLinkDestination(text, closeBracket + 1)
            if (parsedDest != null) {
                val (urlStr, closeParen) = parsedDest
                if (urlStr.startsWith("file://", ignoreCase = true)) {
                    val label = text.substring(openBracket + 1, closeBracket)
                    val standalone = isStandaloneMatch(openBracket..closeParen)
                    appendIfValid(urlStr, label, explicit = true, standaloneLine = standalone, allowSourceCode = false)
                }
                scan = closeParen + 1
                continue
            }
        }
        scan = openBracket + 1
    }

    // 2. Explicit file tags: [文件: ...] / [file: ...] / [附件已保存到电脑: ...] / [attachment: ...]
    for (match in explicitFileTagRegex.findAll(text)) {
        val raw = match.groupValues[1]
        appendIfValid(raw, label = null, explicit = true, standaloneLine = true, allowSourceCode = true)
    }

    // 3. Standalone absolute paths for deliverable file types
    for (match in standaloneDeliverablePathRegex.findAll(text)) {
        val group = match.groups[1] ?: continue
        val standalone = isStandaloneMatch(group.range)
        appendIfValid(group.value, label = null, explicit = false, standaloneLine = standalone, allowSourceCode = false)
    }

    return results
}

fun extractRemoteFileReferences(text: String, generatedFiles: List<String>): List<RemoteFileReference> {
    val base = extractRemoteFileReferences(text).toMutableList()
    if (generatedFiles.isEmpty()) return base
    val seen = base.mapTo(HashSet()) { it.path.replace('\\', '/').lowercase(Locale.ROOT) }
    for (raw in generatedFiles) {
        if (base.size >= 8) break
        val cleaned = raw.trim()
        if (cleaned.isEmpty()) continue
        val isAbsolute = cleaned.startsWith("/") || cleaned.startsWith("~/") || windowsDriveRegex.containsMatchIn(cleaned)
        if (!isAbsolute) continue
        val key = cleaned.replace('\\', '/').lowercase(Locale.ROOT)
        if (!seen.add(key)) continue
        val name = pathLastComponent(cleaned).ifEmpty { cleaned }
        base += RemoteFileReference(path = cleaned, label = name, explicit = false)
    }
    return base
}

fun extractSentAttachmentRefs(text: String): List<RemoteFileReference> {
    if (text.isEmpty()) return emptyList()
    val seen = LinkedHashSet<String>()
    val results = mutableListOf<RemoteFileReference>()
    for (match in sentAttachmentTagRegex.findAll(text)) {
        val raw = match.groupValues[1].trim()
        if (raw.isEmpty() || !seen.add(raw)) continue
        val name = pathLastComponent(raw).ifEmpty { raw }
        results += RemoteFileReference(path = raw, label = name, explicit = true)
    }
    return results
}

fun stripSentAttachmentTags(text: String): String {
    if (text.isEmpty()) return text
    val stripped = stripSentAttachmentTagRegex.replace(text, "")
    return stripped
        .lineSequence()
        .filter { it.trim().isNotEmpty() }
        .joinToString("\n")
        .trim()
}

fun guessMimeType(name: String): String {
    val ext = name.substringAfterLast('.', "").lowercase(Locale.ROOT)
    return when (ext) {
        "md", "markdown" -> "text/markdown"
        "json" -> "application/json"
        "pdf" -> "application/pdf"
        "png" -> "image/png"
        "jpg", "jpeg" -> "image/jpeg"
        "webp" -> "image/webp"
        "gif" -> "image/gif"
        "svg" -> "image/svg+xml"
        "mp4" -> "video/mp4"
        "mov" -> "video/quicktime"
        "webm" -> "video/webm"
        "mp3" -> "audio/mpeg"
        "m4a" -> "audio/mp4"
        "wav" -> "audio/wav"
        "zip" -> "application/zip"
        "pptx" -> "application/vnd.openxmlformats-officedocument.presentationml.presentation"
        "docx" -> "application/vnd.openxmlformats-officedocument.wordprocessingml.document"
        "xlsx" -> "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"
        "csv" -> "text/csv"
        "txt", "log" -> "text/plain"
        "html", "htm" -> "text/html"
        else -> MimeTypeMap.getSingleton().getMimeTypeFromExtension(ext) ?: "application/octet-stream"
    }
}

fun formatFileSize(bytes: Long): String {
    if (bytes < 0L) return ""
    if (bytes < 1024L) return "$bytes B"
    val kb = bytes / 1024.0
    if (kb < 1024.0) return String.format(Locale.US, "%.1f KB", kb)
    val mb = kb / 1024.0
    if (mb < 1024.0) return String.format(Locale.US, "%.1f MB", mb)
    val gb = mb / 1024.0
    return String.format(Locale.US, "%.2f GB", gb)
}

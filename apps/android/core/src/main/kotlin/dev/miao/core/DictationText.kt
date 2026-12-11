package dev.miao.core

/**
 * Text shaping for on-device dictation. Mirrors iOS `DictationText` so CJK spacing
 * and spoken punctuation work identically across platforms.
 */
object DictationText {
    fun merge(base: String, words: String): String {
        if (words.isEmpty()) return base
        if (base.isEmpty()) return words
        if (base.endsWith(" ") || base.endsWith("\n") || base.endsWith("\t")) {
            return base + words
        }
        val last = base.codePointBefore(base.length)
        val unspaced = last in 0x3000..0x303F ||
            last in 0x3040..0x30FF ||
            last in 0x31F0..0x31FF ||
            last in 0x3400..0x4DBF ||
            last in 0x4E00..0x9FFF ||
            last in 0xF900..0xFAFF ||
            last in 0xFF00..0xFFEF ||
            last in 0xAC00..0xD7AF
        val punctuation = "，。！？；：、,.!?;:"
        if (unspaced || (last <= 0xFFFF && punctuation.indexOf(last.toChar()) >= 0)) {
            return base + words
        }
        return "$base $words"
    }

    fun punctuate(words: String, chinese: Boolean): String {
        if (!chinese) return words
        val spoken = listOf(
            "逗号" to "，",
            "句号" to "。",
            "问号" to "？",
            "感叹号" to "！",
            "顿号" to "、",
            "冒号" to "：",
            "分号" to "；",
            "换行" to "\n",
        )
        return spoken.fold(words) { text, (from, to) -> text.replace(from, to) }
    }
}

package dev.miao.app

import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class RemoteFilesTest {
    @Test
    fun standardBase64RoundTripHandlesPlusSlashAndPadding() {
        // Bytes chosen so standard Base64 includes '+', '/', and '=' padding.
        val sample = byteArrayOf(0xFB.toByte(), 0xEF.toByte(), 0xFF.toByte(), 0x3E, 0x3F, 0x00, 0x7F, 0x80.toByte())
        val encoded = encodeStandardBase64(sample)
        assertTrue(encoded.contains('+') || encoded.contains('/'))
        assertTrue(encoded.endsWith("="))
        assertArrayEquals(sample, decodeStandardBase64OrNull(encoded))

        // Also accepts unpadded base64url and line-wrapped standard base64.
        val urlSafe = encoded.replace('+', '-').replace('/', '_').trimEnd('=')
        assertArrayEquals(sample, decodeStandardBase64OrNull(urlSafe))
        assertArrayEquals(sample, decodeStandardBase64OrNull("${encoded.take(4)}\r\n${encoded.drop(4)}"))

        // Rejects invalid base64 rather than returning empty bytes.
        assertNull(decodeStandardBase64OrNull("not!valid@base64"))
        assertNull(decodeStandardBase64OrNull("abcde"))
    }

    @Test
    fun findMarkdownLinkDestinationHandlesAngleBracketsAndBalancedParens() {
        val angleText = "见 [高等数学(上)(上海大学 第二版)v0.11.pdf](<file:///home/u/高等数学(上)(上海大学 第二版)v0.11.pdf>)。"
        val openIdx = angleText.indexOf("](") + 1
        val parsedAngle = findMarkdownLinkDestination(angleText, openIdx)
        assertEquals(
            "file:///home/u/高等数学(上)(上海大学 第二版)v0.11.pdf" to (angleText.length - 2),
            parsedAngle,
        )

        val parenText = "See [exam](file:///tmp/2025(1)/高等数学A(1)试卷.pdf) here"
        val parenIdx = parenText.indexOf("](") + 1
        val parsedParen = findMarkdownLinkDestination(parenText, parenIdx)
        assertEquals(
            "file:///tmp/2025(1)/高等数学A(1)试卷.pdf" to parenText.indexOf(" here") - 1,
            parsedParen,
        )

        val brokenText = "See [broken](file:///tmp/a\nnext line)"
        assertNull(findMarkdownLinkDestination(brokenText, brokenText.indexOf("](") + 1))
    }

    @Test
    fun extractRemoteFileReferencesHandlesAngleBracketAndParenthesizedFileUrls() {
        val msg = "能收到，文件已经可以访问了：[高等数学(上)(上海大学 第二版)v0.11.pdf](<file:///home/dingzg/uploads/高等数学(上)(上海大学 第二版)v0.11.pdf>)"
        val refs = extractRemoteFileReferences(msg)
        assertEquals(1, refs.size)
        assertEquals("/home/dingzg/uploads/高等数学(上)(上海大学 第二版)v0.11.pdf", refs[0].path)
        assertEquals("高等数学(上)(上海大学 第二版)v0.11.pdf", refs[0].label)

        val winMsg = "保存至 [report (final).pdf](file:///C:/Users/demo/report (final).pdf)"
        val winRefs = extractRemoteFileReferences(winMsg)
        assertEquals(1, winRefs.size)
        assertEquals("C:/Users/demo/report (final).pdf", winRefs[0].path)

        val plusPath = parseFileUrlToRemotePath("file:///tmp/C++ 笔记.pdf")
        assertEquals("/tmp/C++ 笔记.pdf", plusPath)
    }
}

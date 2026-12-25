package dev.miao.app.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.BaselineShift
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.unit.TextUnit
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

// ---------------------------------------------------------------------------
// 1. LaTeX Delimiter Extractor (ported from apps/ios/Miao/MathMarkdown.swift)
// ---------------------------------------------------------------------------

sealed class MathMarkdownSegment {
    data class Markdown(val text: String) : MathMarkdownSegment()
    data class DisplayMath(val latex: String) : MathMarkdownSegment()
}

sealed class InlineMathPiece {
    data class Text(val text: String) : InlineMathPiece()
    data class Math(val latex: String) : InlineMathPiece()
}

data class InlineMathMatch(
    val latex: String,
    val endIndexExclusive: Int,
)

object MathMarkdownParser {
    private val mathIndicatorChars: Set<Char> = setOf(
        '=', '+', '-', '*', '/', '^', '_', '\\', '<', '>', '(', ')', '[', ']', '{', '}',
    )

    fun containsMathSyntax(text: String): Boolean =
        text.contains("\\(") || text.contains("\\[") || text.contains('$')

    /**
     * Splits Markdown into alternating [MathMarkdownSegment.Markdown] and
     * [MathMarkdownSegment.DisplayMath] segments (`\[ ... \]` and `$$ ... $$`),
     * respecting fenced code blocks (```` ``` ```` / `~~~`), inline code spans,
     * and escaped delimiters.
     */
    fun splitSegments(input: String): List<MathMarkdownSegment> {
        if (!input.contains("\\[") && !input.contains("$$")) {
            return listOf(MathMarkdownSegment.Markdown(input))
        }

        val normalized = input.replace("\r\n", "\n")
        val n = normalized.length
        val segments = mutableListOf<MathMarkdownSegment>()
        val markdownBuffer = StringBuilder(n)

        var i = 0
        var atLineStart = true
        var activeFenceChar: Char? = null
        var activeFenceCount = 0
        var inlineCodeTicks = 0

        fun flushMarkdown() {
            val trimmed = markdownBuffer.toString().trim()
            if (trimmed.isNotEmpty()) {
                segments.add(MathMarkdownSegment.Markdown(trimmed))
            }
            markdownBuffer.setLength(0)
        }

        while (i < n) {
            if (atLineStart && inlineCodeTicks == 0) {
                var spaces = 0
                while (i + spaces < n && spaces < 4 && normalized[i + spaces] == ' ') {
                    spaces += 1
                }
                val pos = i + spaces
                if (spaces <= 3 && pos < n && (normalized[pos] == '`' || normalized[pos] == '~')) {
                    val fenceChar = normalized[pos]
                    var run = 0
                    while (pos + run < n && normalized[pos + run] == fenceChar) {
                        run += 1
                    }
                    if (run >= 3) {
                        var lineEnd = pos + run
                        while (lineEnd < n && normalized[lineEnd] != '\n') {
                            lineEnd += 1
                        }
                        val rest = normalized.substring(pos + run, lineEnd)
                        val current = activeFenceChar
                        if (current != null) {
                            if (fenceChar == current && run >= activeFenceCount && rest.isBlank()) {
                                activeFenceChar = null
                                activeFenceCount = 0
                            }
                        } else if (fenceChar == '~' || !rest.contains('`')) {
                            activeFenceChar = fenceChar
                            activeFenceCount = run
                        }
                        val endWithNewline = if (lineEnd < n) lineEnd + 1 else lineEnd
                        markdownBuffer.append(normalized, i, endWithNewline)
                        i = endWithNewline
                        atLineStart = true
                        continue
                    }
                }
            }

            val ch = normalized[i]

            if (activeFenceChar != null) {
                markdownBuffer.append(ch)
                atLineStart = (ch == '\n')
                i += 1
                continue
            }

            if (ch == '`') {
                var j = i
                while (j < n && normalized[j] == '`') j += 1
                val run = j - i
                if (inlineCodeTicks == 0) {
                    if (hasMatchingBacktickRun(normalized, j, run)) {
                        inlineCodeTicks = run
                    }
                } else if (run == inlineCodeTicks) {
                    inlineCodeTicks = 0
                }
                markdownBuffer.append(normalized, i, j)
                atLineStart = false
                i = j
                continue
            }

            if (inlineCodeTicks > 0) {
                markdownBuffer.append(ch)
                atLineStart = (ch == '\n')
                i += 1
                continue
            }

            // Match display math: \[ ... \]
            if (ch == '\\' && i + 1 < n && normalized[i + 1] == '[' && hasEvenPrecedingBackslashes(normalized, i, 0)) {
                val closeIdx = findClosingDisplayBracket(normalized, i + 2)
                if (closeIdx != null) {
                    val latex = normalized.substring(i + 2, closeIdx).trim()
                    if (latex.isNotEmpty()) {
                        flushMarkdown()
                        segments.add(MathMarkdownSegment.DisplayMath(latex))
                        i = closeIdx + 2
                        atLineStart = (i < n && normalized[i] == '\n')
                        continue
                    }
                }
            }

            // Match display math: $$ ... $$ (not escaped \$)
            if (ch == '$' && i + 1 < n && normalized[i + 1] == '$' && hasEvenPrecedingBackslashes(normalized, i, 0)) {
                val closeIdx = findClosingDoubleDollar(normalized, i + 2)
                if (closeIdx != null) {
                    val latex = normalized.substring(i + 2, closeIdx).trim()
                    if (latex.isNotEmpty()) {
                        flushMarkdown()
                        segments.add(MathMarkdownSegment.DisplayMath(latex))
                        i = closeIdx + 2
                        atLineStart = (i < n && normalized[i] == '\n')
                        continue
                    }
                }
            }

            markdownBuffer.append(ch)
            atLineStart = (ch == '\n')
            i += 1
        }

        flushMarkdown()
        return if (segments.isEmpty()) listOf(MathMarkdownSegment.Markdown(input)) else segments
    }

    /**
     * Checks whether an inline math span (`\( ... \)` or `$ ... $`) begins at
     * [index] in [text], avoiding escaped `\$`, display `$$`, and currency
     * prose like `$100` or `$5 - $10`.
     */
    fun findInlineMathAt(text: String, index: Int): InlineMathMatch? {
        val n = text.length
        if (index < 0 || index >= n) return null
        val ch = text[index]

        // Match inline math: \( ... \)
        if (ch == '\\' && index + 1 < n && text[index + 1] == '(' && hasEvenPrecedingBackslashes(text, index, 0)) {
            val closeIdx = findClosingInlineParen(text, index + 2)
            if (closeIdx != null) {
                val latex = text.substring(index + 2, closeIdx).trim()
                if (latex.isNotEmpty()) {
                    return InlineMathMatch(latex, closeIdx + 2)
                }
            }
            return null
        }

        // Match inline math: $ ... $ (single dollar, not $$ and not escaped \$)
        if (ch == '$' &&
            hasEvenPrecedingBackslashes(text, index, 0) &&
            (index == 0 || text[index - 1] !in '0'..'9') &&
            (index + 1 < n && text[index + 1] != '$')
        ) {
            val closeIdx = findClosingSingleDollar(text, index + 1)
            if (closeIdx != null) {
                val latex = text.substring(index + 1, closeIdx)
                if (isLikelyInlineMath(latex)) {
                    return InlineMathMatch(latex, closeIdx + 1)
                }
            }
        }
        return null
    }

    /**
     * Splits inline text into plain text and inline math pieces, skipping
     * fenced code blocks, inline code spans, escaped `\$`, and currency prose.
     */
    fun splitInlineMath(input: String): List<InlineMathPiece> {
        if (!input.contains("\\(") && !input.contains('$')) {
            return listOf(InlineMathPiece.Text(input))
        }

        val n = input.length
        val pieces = mutableListOf<InlineMathPiece>()
        val textBuf = StringBuilder(n)

        var i = 0
        var atLineStart = true
        var activeFenceChar: Char? = null
        var activeFenceCount = 0
        var inlineCodeTicks = 0

        fun flushText() {
            if (textBuf.isNotEmpty()) {
                pieces.add(InlineMathPiece.Text(textBuf.toString()))
                textBuf.setLength(0)
            }
        }

        while (i < n) {
            if (atLineStart && inlineCodeTicks == 0) {
                var spaces = 0
                while (i + spaces < n && spaces < 4 && input[i + spaces] == ' ') spaces += 1
                val pos = i + spaces
                if (spaces <= 3 && pos < n && (input[pos] == '`' || input[pos] == '~')) {
                    val fenceChar = input[pos]
                    var run = 0
                    while (pos + run < n && input[pos + run] == fenceChar) run += 1
                    if (run >= 3) {
                        var lineEnd = pos + run
                        while (lineEnd < n && input[lineEnd] != '\n') lineEnd += 1
                        val rest = input.substring(pos + run, lineEnd)
                        val current = activeFenceChar
                        if (current != null) {
                            if (fenceChar == current && run >= activeFenceCount && rest.isBlank()) {
                                activeFenceChar = null
                                activeFenceCount = 0
                            }
                        } else if (fenceChar == '~' || !rest.contains('`')) {
                            activeFenceChar = fenceChar
                            activeFenceCount = run
                        }
                        val endWithNewline = if (lineEnd < n) lineEnd + 1 else lineEnd
                        textBuf.append(input, i, endWithNewline)
                        i = endWithNewline
                        atLineStart = true
                        continue
                    }
                }
            }

            val ch = input[i]
            if (activeFenceChar != null) {
                textBuf.append(ch)
                atLineStart = (ch == '\n')
                i += 1
                continue
            }

            if (ch == '`') {
                var j = i
                while (j < n && input[j] == '`') j += 1
                val run = j - i
                if (inlineCodeTicks == 0) {
                    if (hasMatchingBacktickRun(input, j, run)) inlineCodeTicks = run
                } else if (run == inlineCodeTicks) {
                    inlineCodeTicks = 0
                }
                textBuf.append(input, i, j)
                atLineStart = false
                i = j
                continue
            }

            if (inlineCodeTicks > 0) {
                textBuf.append(ch)
                atLineStart = (ch == '\n')
                i += 1
                continue
            }

            val match = findInlineMathAt(input, i)
            if (match != null) {
                flushText()
                pieces.add(InlineMathPiece.Math(match.latex))
                i = match.endIndexExclusive
                atLineStart = false
                continue
            }

            textBuf.append(ch)
            atLineStart = (ch == '\n')
            i += 1
        }

        flushText()
        return if (pieces.isEmpty()) listOf(InlineMathPiece.Text(input)) else pieces
    }

    /**
     * Tracks open/closed display math delimiters (`$$` and `\[...\]`) across a
     * single line while ignoring inline backtick code spans. Used by
     * [splitForStreaming] so chunks never split in the middle of a display block.
     */
    fun updateDisplayMathState(line: String, activeDelimiter: String?): String? {
        if (!line.contains("\\[") && !line.contains("\\]") && !line.contains("$$")) {
            return activeDelimiter
        }
        var current = activeDelimiter
        val n = line.length
        var i = 0
        var inlineTicks = 0
        while (i < n) {
            val ch = line[i]
            if (ch == '`') {
                var j = i
                while (j < n && line[j] == '`') j += 1
                val run = j - i
                if (inlineTicks == 0) {
                    if (hasMatchingBacktickRun(line, j, run)) inlineTicks = run
                } else if (run == inlineTicks) {
                    inlineTicks = 0
                }
                i = j
                continue
            }
            if (inlineTicks > 0) {
                i += 1
                continue
            }
            when (current) {
                null -> {
                    if (ch == '\\' && i + 1 < n && line[i + 1] == '[' && hasEvenPrecedingBackslashes(line, i, 0)) {
                        current = "\\]"
                        i += 2
                        continue
                    }
                    if (ch == '$' && i + 1 < n && line[i + 1] == '$' && hasEvenPrecedingBackslashes(line, i, 0)) {
                        current = "$$"
                        i += 2
                        continue
                    }
                }
                "\\]" -> {
                    if (ch == '\\' && i + 1 < n && line[i + 1] == ']' && hasEvenPrecedingBackslashes(line, i, 0)) {
                        current = null
                        i += 2
                        continue
                    }
                }
                "$$" -> {
                    if (ch == '$' && i + 1 < n && line[i + 1] == '$' && hasEvenPrecedingBackslashes(line, i, 0)) {
                        current = null
                        i += 2
                        continue
                    }
                }
            }
            i += 1
        }
        return current
    }

    internal fun hasMatchingBacktickRun(text: String, start: Int, run: Int): Boolean {
        var k = start
        val n = text.length
        while (k < n) {
            when (text[k]) {
                '`' -> {
                    var m = k
                    while (m < n && text[m] == '`') m += 1
                    if (m - k == run) return true
                    k = m
                }
                '\n' -> return false
                else -> k += 1
            }
        }
        return false
    }

    private fun hasEvenPrecedingBackslashes(text: String, index: Int, minIndex: Int): Boolean {
        var backslashes = 0
        var k = index - 1
        while (k >= minIndex && text[k] == '\\') {
            backslashes += 1
            k -= 1
        }
        return backslashes % 2 == 0
    }

    private fun findClosingDisplayBracket(text: String, start: Int): Int? {
        var j = start
        val n = text.length
        while (j + 1 < n) {
            if (text[j] == '\\' && text[j + 1] == ']' && hasEvenPrecedingBackslashes(text, j, start)) {
                return j
            }
            j += 1
        }
        return null
    }

    private fun findClosingDoubleDollar(text: String, start: Int): Int? {
        var j = start
        val n = text.length
        while (j + 1 < n) {
            if (text[j] == '$' && text[j + 1] == '$' && hasEvenPrecedingBackslashes(text, j, start)) {
                return j
            }
            j += 1
        }
        return null
    }

    private fun findClosingInlineParen(text: String, start: Int): Int? {
        var j = start
        val n = text.length
        while (j + 1 < n) {
            if (text[j] == '\n') return null
            if (text[j] == '\\' && text[j + 1] == ')' && hasEvenPrecedingBackslashes(text, j, start)) {
                return j
            }
            j += 1
        }
        return null
    }

    private fun findClosingSingleDollar(text: String, start: Int): Int? {
        val n = text.length
        if (start >= n) return null
        if (text[start].isWhitespace() || text[start] == '\n') return null
        var j = start
        while (j < n) {
            val c = text[j]
            if (c == '\n') return null
            if (c == '\\' && j + 1 < n) {
                j += 2
                continue
            }
            if (c == '$') {
                if (j > start && text[j - 1].isWhitespace()) return null
                if (j + 1 < n && text[j + 1] == '$') return null
                if (j + 1 < n && text[j + 1] in '0'..'9') return null
                return j
            }
            j += 1
        }
        return null
    }

    private fun isLikelyInlineMath(raw: String): Boolean {
        val trimmed = raw.trim()
        if (trimmed.isEmpty() || trimmed.length > 240) return false
        // Avoid treating currency prose like "$10 to $20" or "$5 - $10" as math.
        if (trimmed.first() in '0'..'9' && trimmed.contains(' ')) {
            val hasMathIndicator = trimmed.any { it in mathIndicatorChars }
            if (!hasMathIndicator) return false
        }
        return true
    }
}

// ---------------------------------------------------------------------------
// 2. Pure-Kotlin LaTeX AST & Recursive-Descent Parser
// ---------------------------------------------------------------------------

internal enum class MathTextStyle {
    NORMAL,
    ROMAN,
    BOLD,
    ITALIC,
    BLACKBOARD,
    CALLIGRAPHIC,
    MONOSPACE,
    SANS,
}

internal enum class MathAccentKind {
    VEC,
    HAT,
    BAR,
    UNDERLINE,
    TILDE,
    DOT,
    DDOT,
    OVER_LEFT_ARROW,
}

internal sealed class MathNode {
    data class Row(val children: List<MathNode>) : MathNode()
    data class Variable(val text: String) : MathNode()
    data class NumberLit(val text: String) : MathNode()
    data class Operator(val text: String, val spaced: Boolean = true) : MathNode()
    data class Symbol(val text: String, val italic: Boolean = false) : MathNode()
    data class FuncName(val name: String) : MathNode()
    data class StyledText(val text: String, val style: MathTextStyle) : MathNode()
    data class Frac(val numerator: MathNode, val denominator: MathNode) : MathNode()
    data class Binom(val top: MathNode, val bottom: MathNode) : MathNode()
    data class Sqrt(val index: MathNode?, val radicand: MathNode) : MathNode()
    data class Scripts(val base: MathNode, val sup: MathNode?, val sub: MathNode?) : MathNode()
    data class BigOp(
        val symbol: String,
        val isWord: Boolean,
        val limitsOnSide: Boolean,
        val sub: MathNode?,
        val sup: MathNode?,
    ) : MathNode()
    data class Delimited(val left: String, val right: String, val content: MathNode) : MathNode()
    data class Matrix(
        val leftDelim: String,
        val rightDelim: String,
        val rows: List<List<MathNode>>,
        val alignColumnsLeft: Boolean = false,
    ) : MathNode()
    data class Accent(val kind: MathAccentKind, val body: MathNode) : MathNode()
    data class Boxed(val content: MathNode) : MathNode()
    data class Space(val em: Float) : MathNode()
}

internal object LatexSymbols {
    val greekLower: Map<String, String> = mapOf(
        "alpha" to "α", "beta" to "β", "gamma" to "γ", "delta" to "δ",
        "epsilon" to "ϵ", "varepsilon" to "ε", "zeta" to "ζ", "eta" to "η",
        "theta" to "θ", "vartheta" to "ϑ", "iota" to "ι", "kappa" to "κ",
        "varkappa" to "ϰ", "lambda" to "λ", "mu" to "μ", "nu" to "ν",
        "xi" to "ξ", "pi" to "π", "varpi" to "ϖ", "rho" to "ρ",
        "varrho" to "ϱ", "sigma" to "σ", "varsigma" to "ς", "tau" to "τ",
        "upsilon" to "υ", "phi" to "ϕ", "varphi" to "φ", "chi" to "χ",
        "psi" to "ψ", "omega" to "ω",
    )

    val greekUpper: Map<String, String> = mapOf(
        "Gamma" to "Γ", "Delta" to "Δ", "Theta" to "Θ", "Lambda" to "Λ",
        "Xi" to "Ξ", "Pi" to "Π", "Sigma" to "Σ", "Upsilon" to "Υ",
        "Phi" to "Φ", "Psi" to "Ψ", "Omega" to "Ω",
    )

    val relationsAndBinOps: Map<String, String> = mapOf(
        // Relations
        "le" to "≤", "leq" to "≤", "leqslant" to "⩽",
        "ge" to "≥", "geq" to "≥", "geqslant" to "⩾",
        "ne" to "≠", "neq" to "≠", "approx" to "≈", "equiv" to "≡",
        "sim" to "∼", "simeq" to "≃", "cong" to "≅", "propto" to "∝",
        "ll" to "≪", "gg" to "≫", "prec" to "≺", "succ" to "≻",
        "preceq" to "⪯", "succeq" to "⪰", "perp" to "⊥", "parallel" to "∥",
        "mid" to "∣", "nmid" to "∤", "asymp" to "≍", "doteq" to "≐",
        "triangleq" to "≜", "models" to "⊨", "vdash" to "⊢", "dashv" to "⊣",
        "coloneqq" to "≔", "eqqcolon" to "≕", "bowtie" to "⋈",
        // Set relations
        "in" to "∈", "notin" to "∉", "ni" to "∋", "owns" to "∋",
        "subset" to "⊂", "supset" to "⊃", "subseteq" to "⊆", "supseteq" to "⊇",
        "subsetneq" to "⊊", "supsetneq" to "⊋", "nsubseteq" to "⊈", "nsupseteq" to "⊉",
        "sqsubset" to "⊏", "sqsupset" to "⊐", "sqsubseteq" to "⊑", "sqsupseteq" to "⊒",
        // Binary operators
        "pm" to "±", "mp" to "∓", "times" to "×", "div" to "÷",
        "cdot" to "·", "ast" to "∗", "star" to "⋆", "circ" to "∘",
        "bullet" to "•", "oplus" to "⊕", "ominus" to "⊖", "otimes" to "⊗",
        "oslash" to "⊘", "odot" to "⊙", "wedge" to "∧", "land" to "∧",
        "vee" to "∨", "lor" to "∨", "cap" to "∩", "cup" to "∪",
        "setminus" to "∖", "smallsetminus" to "∖", "uplus" to "⊎",
        "sqcap" to "⊓", "sqcup" to "⊔", "amalg" to "⨿", "wr" to "≀",
        "triangleleft" to "◁", "triangleright" to "▷",
        // Arrows
        "to" to "→", "rightarrow" to "→", "leftarrow" to "←", "gets" to "←",
        "leftrightarrow" to "↔", "Rightarrow" to "⇒", "Leftarrow" to "⇐",
        "Leftrightarrow" to "⇔", "mapsto" to "↦", "longmapsto" to "⟼",
        "longrightarrow" to "⟶", "longleftarrow" to "⟵", "longleftrightarrow" to "⟷",
        "Longrightarrow" to "⟹", "Longleftarrow" to "⟸", "Longleftrightarrow" to "⟺",
        "implies" to "⟹", "impliedby" to "⟸", "iff" to "⟺",
        "uparrow" to "↑", "downarrow" to "↓", "updownarrow" to "↕",
        "Uparrow" to "⇑", "Downarrow" to "⇓", "Updownarrow" to "⇕",
        "nearrow" to "↗", "searrow" to "↘", "swarrow" to "↙", "nwarrow" to "↖",
        "hookrightarrow" to "↪", "hookleftarrow" to "↩",
        "rightharpoonup" to "⇀", "leftharpoonup" to "↼", "rightleftharpoons" to "⇌",
        "leadsto" to "↝", "twoheadrightarrow" to "↠",
    )

    val standaloneSymbols: Map<String, String> = mapOf(
        "infty" to "∞", "partial" to "∂", "nabla" to "∇", "hbar" to "ℏ",
        "ell" to "ℓ", "wp" to "℘", "Re" to "ℜ", "Im" to "ℑ", "aleph" to "ℵ",
        "emptyset" to "∅", "varnothing" to "∅",
        "forall" to "∀", "exists" to "∃", "nexists" to "∄",
        "neg" to "¬", "lnot" to "¬", "top" to "⊤", "bot" to "⊥",
        "therefore" to "∴", "because" to "∵",
        "angle" to "∠", "measuredangle" to "∡", "triangle" to "△",
        "square" to "□", "blacksquare" to "■", "diamond" to "◇", "lozenge" to "◊",
        "prime" to "′", "degree" to "°",
        "ldots" to "…", "dots" to "…", "cdots" to "⋯", "vdots" to "⋮", "ddots" to "⋱",
        "dagger" to "†", "ddagger" to "‡", "checkmark" to "✓",
        "S" to "§", "P" to "¶", "pounds" to "£", "yen" to "¥",
        "sharp" to "♯", "flat" to "♭", "natural" to "♮", "surd" to "√",
        "imath" to "ı", "jmath" to "ȷ", "eth" to "ð", "mho" to "℧",
        "clubsuit" to "♣", "diamondsuit" to "♢", "heartsuit" to "♡", "spadesuit" to "♠",
        "colon" to ":",
    )

    val bigSymbolOps: Map<String, Pair<String, Boolean>> = mapOf(
        // command -> (unicode symbol, limitsOnSide)
        "sum" to ("∑" to false),
        "prod" to ("∏" to false),
        "coprod" to ("∐" to false),
        "int" to ("∫" to true),
        "iint" to ("∬" to true),
        "iiint" to ("∭" to true),
        "oint" to ("∮" to true),
        "bigcup" to ("⋃" to false),
        "bigcap" to ("⋂" to false),
        "bigoplus" to ("⨁" to false),
        "bigotimes" to ("⨂" to false),
        "bigvee" to ("⋁" to false),
        "bigwedge" to ("⋀" to false),
        "bigsqcup" to ("⨆" to false),
        "biguplus" to ("⨄" to false),
    )

    val limitWordOps: Map<String, String> = mapOf(
        "lim" to "lim", "limsup" to "lim sup", "liminf" to "lim inf",
        "max" to "max", "min" to "min", "sup" to "sup", "inf" to "inf",
        "argmax" to "arg max", "argmin" to "arg min", "det" to "det", "Pr" to "Pr",
    )

    val namedFunctions: Set<String> = setOf(
        "sin", "cos", "tan", "cot", "sec", "csc",
        "arcsin", "arccos", "arctan", "sinh", "cosh", "tanh", "coth",
        "log", "ln", "lg", "exp", "arg", "dim", "deg", "gcd", "hom", "ker",
        "mod", "bmod", "pmod", "rank", "tr", "diag", "sgn", "sign", "Var", "Cov", "span",
    )

    val delimiterNames: Map<String, String> = mapOf(
        "(" to "(", ")" to ")", "[" to "[", "]" to "]",
        "{" to "{", "}" to "}", "\\{" to "{", "\\}" to "}",
        "|" to "|", "\\|" to "‖", "vert" to "|", "Vert" to "‖",
        "lvert" to "|", "rvert" to "|", "lVert" to "‖", "rVert" to "‖",
        "langle" to "⟨", "rangle" to "⟩",
        "lfloor" to "⌊", "rfloor" to "⌋",
        "lceil" to "⌈", "rceil" to "⌉",
        "/" to "/", "backslash" to "\\", "." to "",
    )

    fun toBlackboard(text: String): String = buildString(text.length * 2) {
        for (c in text) {
            when (c) {
                'C' -> append('\u2102')
                'H' -> append('\u210D')
                'N' -> append('\u2115')
                'P' -> append('\u2119')
                'Q' -> append('\u211A')
                'R' -> append('\u211D')
                'Z' -> append('\u2124')
                in 'A'..'Z' -> append(String(Character.toChars(0x1D538 + (c - 'A'))))
                in '0'..'9' -> append(String(Character.toChars(0x1D7D8 + (c - '0'))))
                else -> append(c)
            }
        }
    }

    fun toCalligraphic(text: String): String = buildString(text.length * 2) {
        for (c in text) {
            when (c) {
                'B' -> append('\u212C')
                'E' -> append('\u2130')
                'F' -> append('\u2131')
                'H' -> append('\u210B')
                'I' -> append('\u2110')
                'L' -> append('\u2112')
                'M' -> append('\u2133')
                'R' -> append('\u211B')
                in 'A'..'Z' -> append(String(Character.toChars(0x1D49C + (c - 'A'))))
                else -> append(c)
            }
        }
    }
}

internal class LatexParser private constructor(private val src: String) {
    private var pos = 0
    private val n = src.length

    companion object {
        fun parse(latex: String): MathNode {
            val cleaned = latex.trim()
            if (cleaned.isEmpty()) return MathNode.Row(emptyList())
            val parser = LatexParser(cleaned)
            return parser.parseTopLevel()
        }
    }

    private fun parseTopLevel(): MathNode {
        val rows = mutableListOf<MathNode>()
        val current = parseSequence(stopOnRowBreak = true)
        if (pos < n && isRowBreak()) {
            rows.add(current)
            while (pos < n && isRowBreak()) {
                consumeRowBreak()
                val next = parseSequence(stopOnRowBreak = true)
                if (!isEmptyNode(next)) {
                    rows.add(next)
                }
            }
            if (rows.size > 1) {
                return MathNode.Matrix(
                    leftDelim = "",
                    rightDelim = "",
                    rows = rows.map { listOf(it) },
                    alignColumnsLeft = true,
                )
            }
            return rows.firstOrNull() ?: current
        }
        return current
    }

    private fun isRowBreak(): Boolean =
        pos + 1 < n && src[pos] == '\\' && src[pos + 1] == '\\'

    private fun consumeRowBreak() {
        if (!isRowBreak()) return
        pos += 2
        skipSpaces()
        // Optional spacing argument like \\[4pt]
        if (pos < n && src[pos] == '[') {
            val close = src.indexOf(']', pos + 1)
            if (close != -1 && close - pos <= 16) {
                pos = close + 1
            }
        }
    }

    private fun isEmptyNode(node: MathNode): Boolean =
        node is MathNode.Row && node.children.isEmpty()

    private fun skipSpaces() {
        while (pos < n && src[pos].isWhitespace()) pos += 1
    }

    private fun peekCommandName(): String? {
        if (pos >= n || src[pos] != '\\') return null
        var j = pos + 1
        if (j >= n) return null
        if (!src[j].isLetter()) return src[j].toString()
        while (j < n && src[j].isLetter()) j += 1
        return src.substring(pos + 1, j)
    }

    private fun readCommandName(): String {
        if (pos >= n || src[pos] != '\\') return ""
        pos += 1
        if (pos >= n) return ""
        if (!src[pos].isLetter()) {
            val single = src[pos].toString()
            pos += 1
            return single
        }
        val start = pos
        while (pos < n && src[pos].isLetter()) pos += 1
        return src.substring(start, pos)
    }

    private fun parseSequence(
        stopAtBrace: Boolean = false,
        stopAtRight: Boolean = false,
        stopAtEnvEnd: String? = null,
        stopOnAmpersand: Boolean = false,
        stopOnRowBreak: Boolean = false,
    ): MathNode {
        val items = mutableListOf<MathNode>()
        var infixOp: String? = null
        var infixSplitIndex = -1

        while (pos < n) {
            skipSpaces()
            if (pos >= n) break
            val c = src[pos]

            if (stopAtBrace && c == '}') {
                pos += 1
                break
            }
            if (stopOnAmpersand && c == '&') break
            if (stopOnRowBreak && isRowBreak()) break
            if (stopAtRight && c == '\\' && peekCommandName() == "right") break
            if (stopAtEnvEnd != null && c == '\\' && peekCommandName() == "end") break

            // Handle classic TeX infix \over / \choose
            if (c == '\\') {
                val cmd = peekCommandName()
                if (cmd == "over" || cmd == "choose") {
                    readCommandName()
                    infixOp = cmd
                    infixSplitIndex = items.size
                    continue
                }
            }

            val startPos = pos
            val node = parseAtomWithScripts()
            if (node != null) {
                items.add(node)
            } else if (pos == startPos) {
                // Guarantee forward progress on any unexpected token
                pos += 1
            }
        }

        if (infixOp != null && infixSplitIndex >= 0) {
            val leftNode = collapseRow(items.subList(0, infixSplitIndex))
            val rightNode = collapseRow(items.subList(infixSplitIndex, items.size))
            return if (infixOp == "choose") {
                MathNode.Binom(leftNode, rightNode)
            } else {
                MathNode.Frac(leftNode, rightNode)
            }
        }

        return collapseRow(items)
    }

    private fun collapseRow(items: List<MathNode>): MathNode = when (items.size) {
        0 -> MathNode.Row(emptyList())
        1 -> items[0]
        else -> MathNode.Row(items)
    }

    private fun parseAtomWithScripts(): MathNode? {
        skipSpaces()
        if (pos >= n) return null

        val base: MathNode = when (src[pos]) {
            '^', '_' -> MathNode.Row(emptyList())
            else -> parseAtom() ?: return null
        }

        // Collect optional \limits / \nolimits, primes ', subscripts _, superscripts ^
        var sup: MathNode? = null
        var sub: MathNode? = null
        val primes = StringBuilder()

        while (pos < n) {
            skipSpaces()
            if (pos >= n) break
            if (src[pos] == '\\') {
                val cmd = peekCommandName()
                if (cmd == "limits" || cmd == "nolimits") {
                    readCommandName()
                    continue
                }
            }
            when (src[pos]) {
                '\'' -> {
                    pos += 1
                    primes.append('′')
                }
                '^' -> {
                    pos += 1
                    val arg = parseArgument()
                    sup = if (sup == null) arg else MathNode.Row(listOf(sup, arg))
                }
                '_' -> {
                    pos += 1
                    val arg = parseArgument()
                    sub = if (sub == null) arg else MathNode.Row(listOf(sub, arg))
                }
                else -> break
            }
        }

        val effectiveBase = if (primes.isNotEmpty()) {
            val primeText = when (primes.length) {
                1 -> "′"
                2 -> "″"
                3 -> "‴"
                else -> primes.toString()
            }
            MathNode.Row(listOf(base, MathNode.Symbol(primeText)))
        } else {
            base
        }

        if (sup == null && sub == null) return effectiveBase

        if (effectiveBase is MathNode.BigOp && effectiveBase.sup == null && effectiveBase.sub == null) {
            return effectiveBase.copy(sup = sup, sub = sub)
        }
        return MathNode.Scripts(base = effectiveBase, sup = sup, sub = sub)
    }

    private fun parseArgument(): MathNode {
        skipSpaces()
        if (pos >= n) return MathNode.Row(emptyList())
        return if (src[pos] == '{') {
            pos += 1
            parseSequence(stopAtBrace = true)
        } else {
            parseAtom(singleCharOnly = true) ?: MathNode.Row(emptyList())
        }
    }

    private fun parseRawBraceGroup(): String {
        skipSpaces()
        if (pos >= n) return ""
        if (src[pos] != '{') {
            val c = src[pos]
            pos += 1
            return c.toString()
        }
        pos += 1
        var depth = 1
        val sb = StringBuilder()
        while (pos < n && depth > 0) {
            val c = src[pos]
            when {
                c == '\\' && pos + 1 < n -> {
                    val next = src[pos + 1]
                    if (next == '{' || next == '}' || next == '%' || next == '$' || next == '&' || next == '_' || next == '#') {
                        sb.append(next)
                        pos += 2
                    } else {
                        sb.append(c)
                        pos += 1
                    }
                }
                c == '{' -> {
                    depth += 1
                    sb.append(c)
                    pos += 1
                }
                c == '}' -> {
                    depth -= 1
                    if (depth > 0) sb.append(c)
                    pos += 1
                }
                else -> {
                    sb.append(c)
                    pos += 1
                }
            }
        }
        return sb.toString()
    }

    private fun parseAtom(singleCharOnly: Boolean = false): MathNode? {
        skipSpaces()
        if (pos >= n) return null
        val c = src[pos]

        return when {
            c == '{' -> {
                pos += 1
                parseSequence(stopAtBrace = true)
            }
            c == '}' -> {
                pos += 1
                null
            }
            c == '\\' -> parseCommand()
            c in '0'..'9' -> {
                if (singleCharOnly) {
                    pos += 1
                    MathNode.NumberLit(c.toString())
                } else {
                    val start = pos
                    while (pos < n && (src[pos] in '0'..'9' || (src[pos] == '.' && pos + 1 < n && src[pos + 1] in '0'..'9'))) {
                        pos += 1
                    }
                    MathNode.NumberLit(src.substring(start, pos))
                }
            }
            c.isLetter() -> {
                pos += 1
                MathNode.Variable(c.toString())
            }
            c == '-' -> {
                pos += 1
                MathNode.Operator("−", spaced = true)
            }
            c == '+' || c == '=' || c == '<' || c == '>' -> {
                pos += 1
                MathNode.Operator(c.toString(), spaced = true)
            }
            c == ',' || c == ';' || c == ':' -> {
                pos += 1
                MathNode.Operator(c.toString(), spaced = false)
            }
            c == '~' -> {
                pos += 1
                MathNode.Space(0.33f)
            }
            c == '*' -> {
                pos += 1
                MathNode.Operator("∗", spaced = true)
            }
            else -> {
                pos += 1
                MathNode.Symbol(c.toString())
            }
        }
    }

    private fun parseDelimiterToken(): String {
        skipSpaces()
        if (pos >= n) return ""
        val c = src[pos]
        if (c == '\\') {
            val cmd = readCommandName()
            return LatexSymbols.delimiterNames["\\$cmd"]
                ?: LatexSymbols.delimiterNames[cmd]
                ?: cmd
        }
        pos += 1
        return LatexSymbols.delimiterNames[c.toString()] ?: c.toString()
    }

    private fun parseCommand(): MathNode? {
        val cmd = readCommandName()
        if (cmd.isEmpty()) return null

        return when (cmd) {
            // Fractions & binomials
            "frac", "dfrac", "tfrac", "cfrac" -> {
                val num = parseArgument()
                val den = parseArgument()
                MathNode.Frac(num, den)
            }
            "binom", "dbinom", "tbinom" -> {
                val top = parseArgument()
                val bottom = parseArgument()
                MathNode.Binom(top, bottom)
            }

            // Roots
            "sqrt" -> {
                skipSpaces()
                val index = if (pos < n && src[pos] == '[') {
                    pos += 1
                    val end = findMatchingBracket(pos)
                    val inner = src.substring(pos, end)
                    pos = if (end < n) end + 1 else n
                    parse(inner)
                } else null
                val radicand = parseArgument()
                MathNode.Sqrt(index, radicand)
            }

            // Scalable delimiters
            "left" -> {
                val left = parseDelimiterToken()
                val body = parseSequence(stopAtRight = true)
                val right = if (pos < n && src[pos] == '\\' && peekCommandName() == "right") {
                    readCommandName()
                    parseDelimiterToken()
                } else ""
                MathNode.Delimited(left, right, body)
            }
            "right" -> null
            "big", "Big", "bigg", "Bigg",
            "bigl", "bigr", "Bigl", "Bigr",
            "biggl", "biggr", "Biggl", "Biggr",
            "middle" -> {
                val delim = parseDelimiterToken()
                if (delim.isEmpty()) null else MathNode.Symbol(delim)
            }

            // Environments (matrices, cases, aligned, etc.)
            "begin" -> parseEnvironment()
            "end" -> {
                parseRawBraceGroup()
                null
            }

            // Accents & bars
            "vec", "overrightarrow" -> MathNode.Accent(MathAccentKind.VEC, parseArgument())
            "overleftarrow" -> MathNode.Accent(MathAccentKind.OVER_LEFT_ARROW, parseArgument())
            "hat", "widehat" -> MathNode.Accent(MathAccentKind.HAT, parseArgument())
            "bar", "overline" -> MathNode.Accent(MathAccentKind.BAR, parseArgument())
            "underline" -> MathNode.Accent(MathAccentKind.UNDERLINE, parseArgument())
            "tilde", "widetilde" -> MathNode.Accent(MathAccentKind.TILDE, parseArgument())
            "dot" -> MathNode.Accent(MathAccentKind.DOT, parseArgument())
            "ddot" -> MathNode.Accent(MathAccentKind.DDOT, parseArgument())
            "boxed" -> MathNode.Boxed(parseArgument())

            // Text & font styles
            "text", "mbox", "hbox", "textrm" -> MathNode.StyledText(parseRawBraceGroup(), MathTextStyle.NORMAL)
            "textbf" -> MathNode.StyledText(parseRawBraceGroup(), MathTextStyle.BOLD)
            "textit" -> MathNode.StyledText(parseRawBraceGroup(), MathTextStyle.ITALIC)
            "mathrm", "rm" -> MathNode.StyledText(parseRawBraceGroup(), MathTextStyle.ROMAN)
            "mathbf", "bf", "boldsymbol", "bm" -> MathNode.StyledText(parseRawBraceGroup(), MathTextStyle.BOLD)
            "mathit", "it" -> MathNode.StyledText(parseRawBraceGroup(), MathTextStyle.ITALIC)
            "mathbb" -> MathNode.StyledText(parseRawBraceGroup(), MathTextStyle.BLACKBOARD)
            "mathcal", "mathscr" -> MathNode.StyledText(parseRawBraceGroup(), MathTextStyle.CALLIGRAPHIC)
            "mathtt", "tt" -> MathNode.StyledText(parseRawBraceGroup(), MathTextStyle.MONOSPACE)
            "mathsf", "sf" -> MathNode.StyledText(parseRawBraceGroup(), MathTextStyle.SANS)
            "operatorname" -> {
                skipSpaces()
                if (pos < n && src[pos] == '*') pos += 1
                MathNode.FuncName(parseRawBraceGroup())
            }

            // Negated relations (\not =, \not\in, etc.)
            "not" -> parseNegatedRelation()

            // Spacing commands
            "," -> MathNode.Space(0.17f)
            ":", ">" -> MathNode.Space(0.22f)
            ";" -> MathNode.Space(0.28f)
            " " -> MathNode.Space(0.33f)
            "!" -> MathNode.Space(0f)
            "quad" -> MathNode.Space(1.0f)
            "qquad" -> MathNode.Space(2.0f)
            "hspace", "vspace" -> {
                parseRawBraceGroup()
                MathNode.Space(0.5f)
            }

            // Escaped literal characters
            "{", "}", "%", "$", "#", "&", "_" -> MathNode.Symbol(cmd)
            "|" -> MathNode.Symbol("‖")
            "backslash" -> MathNode.Symbol("\\")

            // Layout hints / macros to ignore or unwrap gracefully
            "displaystyle", "textstyle", "scriptstyle", "scriptscriptstyle",
            "allowbreak", "notag", "nonumber", "limits", "nolimits",
            "phantom", "hphantom", "vphantom" -> {
                if (cmd.endsWith("phantom")) parseRawBraceGroup()
                null
            }
            "label" -> {
                parseRawBraceGroup()
                null
            }
            "tag" -> {
                val t = parseRawBraceGroup()
                MathNode.StyledText(" ($t)", MathTextStyle.NORMAL)
            }
            "color" -> {
                parseRawBraceGroup()
                null
            }
            "textcolor" -> {
                parseRawBraceGroup()
                parseArgument()
            }
            "cancel", "bcancel", "xcancel", "mathclap", "mathrlap", "mathllap" -> parseArgument()
            "substack" -> parseSubstack()

            else -> resolveNamedCommand(cmd)
        }
    }

    private fun resolveNamedCommand(cmd: String): MathNode {
        LatexSymbols.bigSymbolOps[cmd]?.let { (sym, limitsOnSide) ->
            return MathNode.BigOp(sym, isWord = false, limitsOnSide = limitsOnSide, sub = null, sup = null)
        }
        LatexSymbols.limitWordOps[cmd]?.let { word ->
            return MathNode.BigOp(word, isWord = true, limitsOnSide = false, sub = null, sup = null)
        }
        if (cmd in LatexSymbols.namedFunctions) {
            val label = if (cmd == "bmod" || cmd == "pmod") "mod" else cmd
            return MathNode.FuncName(label)
        }
        LatexSymbols.greekLower[cmd]?.let { return MathNode.Symbol(it, italic = true) }
        LatexSymbols.greekUpper[cmd]?.let { return MathNode.Symbol(it, italic = false) }
        LatexSymbols.relationsAndBinOps[cmd]?.let { return MathNode.Operator(it, spaced = true) }
        LatexSymbols.standaloneSymbols[cmd]?.let { return MathNode.Symbol(it, italic = false) }
        LatexSymbols.delimiterNames[cmd]?.let { return MathNode.Symbol(it, italic = false) }
        return MathNode.FuncName(cmd)
    }

    private fun parseNegatedRelation(): MathNode {
        skipSpaces()
        if (pos >= n) return MathNode.Symbol("̸")
        if (src[pos] == '=') {
            pos += 1
            return MathNode.Operator("≠", spaced = true)
        }
        if (src[pos] == '<') {
            pos += 1
            return MathNode.Operator("≮", spaced = true)
        }
        if (src[pos] == '>') {
            pos += 1
            return MathNode.Operator("≯", spaced = true)
        }
        if (src[pos] == '\\') {
            val next = readCommandName()
            val mapped = when (next) {
                "in" -> "∉"
                "equiv" -> "≢"
                "subset" -> "⊄"
                "subseteq" -> "⊈"
                "supset" -> "⊅"
                "supseteq" -> "⊉"
                "sim" -> "≁"
                "approx" -> "≉"
                "cong" -> "≇"
                "mid" -> "∤"
                "parallel" -> "∦"
                else -> "¬" + (LatexSymbols.relationsAndBinOps[next] ?: next)
            }
            return MathNode.Operator(mapped, spaced = true)
        }
        return MathNode.Symbol("¬")
    }

    private fun parseSubstack(): MathNode {
        val raw = parseRawBraceGroup()
        val parts = raw.split("\\\\").map { parse(it.trim()) }.filterNot { isEmptyNode(it) }
        return if (parts.size <= 1) {
            parts.firstOrNull() ?: MathNode.Row(emptyList())
        } else {
            MathNode.Matrix("", "", parts.map { listOf(it) }, alignColumnsLeft = false)
        }
    }

    private fun parseEnvironment(): MathNode {
        val env = parseRawBraceGroup().trim()
        // Consume optional column spec for \begin{array}{ccc}
        if (env == "array") {
            skipSpaces()
            if (pos < n && src[pos] == '{') parseRawBraceGroup()
        }

        val rows = mutableListOf<List<MathNode>>()
        var currentRow = mutableListOf<MathNode>()

        while (pos < n) {
            skipSpaces()
            if (pos >= n) break
            if (src[pos] == '\\' && peekCommandName() == "end") {
                readCommandName()
                parseRawBraceGroup()
                break
            }
            val cell = parseSequence(
                stopAtEnvEnd = env,
                stopOnAmpersand = true,
                stopOnRowBreak = true,
            )
            currentRow.add(cell)

            skipSpaces()
            when {
                pos < n && src[pos] == '&' -> {
                    pos += 1
                }
                pos < n && isRowBreak() -> {
                    consumeRowBreak()
                    rows.add(currentRow)
                    currentRow = mutableListOf()
                }
                pos < n && src[pos] == '\\' && peekCommandName() == "end" -> {
                    readCommandName()
                    parseRawBraceGroup()
                    break
                }
                else -> break
            }
        }

        if (currentRow.isNotEmpty() && !currentRow.all { isEmptyNode(it) }) {
            rows.add(currentRow)
        }

        val (leftDelim, rightDelim, alignLeft) = when (env) {
            "pmatrix", "psmallmatrix" -> Triple("(", ")", false)
            "bmatrix", "bsmallmatrix" -> Triple("[", "]", false)
            "Bmatrix", "Bsmallmatrix" -> Triple("{", "}", false)
            "vmatrix", "vsmallmatrix" -> Triple("|", "|", false)
            "Vmatrix", "Vsmallmatrix" -> Triple("‖", "‖", false)
            "cases", "dcases" -> Triple("{", "", true)
            "rcases" -> Triple("", "}", true)
            "aligned", "align", "align*", "split", "eqnarray", "eqnarray*", "flalign", "flalign*" ->
                Triple("", "", true)
            else -> Triple("", "", false)
        }

        return MathNode.Matrix(
            leftDelim = leftDelim,
            rightDelim = rightDelim,
            rows = rows,
            alignColumnsLeft = alignLeft,
        )
    }

    private fun findMatchingBracket(start: Int): Int {
        var i = start
        var braceDepth = 0
        while (i < n) {
            when (src[i]) {
                '\\' -> i += 2
                '{' -> { braceDepth += 1; i += 1 }
                '}' -> { braceDepth = (braceDepth - 1).coerceAtLeast(0); i += 1 }
                ']' -> if (braceDepth == 0) return i else i += 1
                else -> i += 1
            }
        }
        return n
    }
}

// ---------------------------------------------------------------------------
// 3. Pure-Compose Structural Display Math Renderer
// ---------------------------------------------------------------------------

@Composable
fun DisplayMathBlock(
    latex: String,
    textColor: Color,
    modifier: Modifier = Modifier,
) {
    val palette = LocalMiaoPalette.current
    val ast = remember(latex) { LatexParser.parse(latex) }

    Surface(
        shape = RoundedCornerShape(10.dp),
        color = palette.subtleFill,
        modifier = modifier.fillMaxWidth(),
    ) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .horizontalScroll(rememberScrollState())
                .padding(horizontal = 14.dp, vertical = 10.dp),
            horizontalArrangement = Arrangement.Center,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            MathNodeView(
                node = ast,
                textColor = textColor,
                fontSizeSp = 17f,
            )
        }
    }
}

@Composable
private fun MathNodeView(
    node: MathNode,
    textColor: Color,
    fontSizeSp: Float,
) {
    when (node) {
        is MathNode.Row -> {
            Row(verticalAlignment = Alignment.CenterVertically) {
                node.children.forEachIndexed { idx, child ->
                    val prev = if (idx > 0) node.children[idx - 1] else null
                    val isUnarySign = child is MathNode.Operator &&
                        (child.text == "−" || child.text == "+") &&
                        isUnaryPosition(prev)
                    if (isUnarySign) {
                        Text(
                            text = child.text,
                            color = textColor,
                            fontSize = fontSizeSp.sp,
                            fontFamily = FontFamily.Serif,
                        )
                    } else {
                        MathNodeView(child, textColor, fontSizeSp)
                    }
                }
            }
        }

        is MathNode.Variable -> {
            Text(
                text = node.text,
                color = textColor,
                fontSize = fontSizeSp.sp,
                fontFamily = FontFamily.Serif,
                fontStyle = FontStyle.Italic,
            )
        }

        is MathNode.NumberLit -> {
            Text(
                text = node.text,
                color = textColor,
                fontSize = fontSizeSp.sp,
                fontFamily = FontFamily.Serif,
            )
        }

        is MathNode.Operator -> {
            val hPad = if (node.spaced) (fontSizeSp * 0.16f).dp else 0.dp
            val endPad = if (!node.spaced && (node.text == "," || node.text == ";")) (fontSizeSp * 0.18f).dp else 0.dp
            Text(
                text = node.text,
                color = textColor,
                fontSize = fontSizeSp.sp,
                fontFamily = FontFamily.Serif,
                modifier = Modifier.padding(start = hPad, end = if (node.spaced) hPad else endPad),
            )
        }

        is MathNode.Symbol -> {
            Text(
                text = node.text,
                color = textColor,
                fontSize = fontSizeSp.sp,
                fontFamily = FontFamily.Serif,
                fontStyle = if (node.italic) FontStyle.Italic else FontStyle.Normal,
            )
        }

        is MathNode.FuncName -> {
            Text(
                text = node.name,
                color = textColor,
                fontSize = fontSizeSp.sp,
                fontFamily = FontFamily.Serif,
                modifier = Modifier.padding(end = (fontSizeSp * 0.14f).dp),
            )
        }

        is MathNode.StyledText -> {
            val (rendered, family, weight, style) = resolveStyledText(node)
            Text(
                text = rendered,
                color = textColor,
                fontSize = fontSizeSp.sp,
                fontFamily = family,
                fontWeight = weight,
                fontStyle = style,
            )
        }

        is MathNode.Frac -> {
            val childSize = (fontSizeSp * 0.84f).coerceAtLeast(11f)
            Column(
                horizontalAlignment = Alignment.CenterHorizontally,
                modifier = Modifier
                    .width(IntrinsicSize.Max)
                    .padding(horizontal = 3.dp),
            ) {
                Box(
                    contentAlignment = Alignment.Center,
                    modifier = Modifier.padding(horizontal = 3.dp, vertical = 1.dp),
                ) {
                    MathNodeView(node.numerator, textColor, childSize)
                }
                Box(
                    modifier = Modifier
                        .fillMaxWidth()
                        .height(1.dp)
                        .background(textColor.copy(alpha = 0.85f)),
                )
                Box(
                    contentAlignment = Alignment.Center,
                    modifier = Modifier.padding(horizontal = 3.dp, vertical = 1.dp),
                ) {
                    MathNodeView(node.denominator, textColor, childSize)
                }
            }
        }

        is MathNode.Binom -> {
            val childSize = (fontSizeSp * 0.84f).coerceAtLeast(11f)
            DelimitedBox(left = "(", right = ")", textColor = textColor) {
                Column(
                    horizontalAlignment = Alignment.CenterHorizontally,
                    verticalArrangement = Arrangement.spacedBy(2.dp),
                    modifier = Modifier.padding(horizontal = 2.dp),
                ) {
                    MathNodeView(node.top, textColor, childSize)
                    MathNodeView(node.bottom, textColor, childSize)
                }
            }
        }

        is MathNode.Sqrt -> {
            val indexSize = (fontSizeSp * 0.62f).coerceAtLeast(9.5f)
            val radicalLead = (fontSizeSp * 0.72f).dp
            Box(modifier = Modifier.padding(horizontal = 2.dp)) {
                if (node.index != null) {
                    Box(
                        modifier = Modifier
                            .align(Alignment.TopStart)
                            .padding(end = 2.dp),
                    ) {
                        MathNodeView(node.index, textColor, indexSize)
                    }
                }
                val extraLeft = if (node.index != null) (fontSizeSp * 0.28f).dp else 0.dp
                Box(
                    modifier = Modifier
                        .padding(start = extraLeft)
                        .drawBehind {
                            val strokeW = 1.25.dp.toPx()
                            val leadPx = radicalLead.toPx()
                            val topY = strokeW * 1.2f
                            val h = size.height
                            val path = Path().apply {
                                moveTo(0f, h * 0.56f)
                                lineTo(leadPx * 0.28f, h * 0.48f)
                                lineTo(leadPx * 0.56f, h - strokeW)
                                lineTo(leadPx * 0.96f, topY)
                                lineTo(size.width, topY)
                            }
                            drawPath(
                                path = path,
                                color = textColor,
                                style = Stroke(
                                    width = strokeW,
                                    cap = StrokeCap.Round,
                                    join = StrokeJoin.Round,
                                ),
                            )
                        }
                        .padding(start = radicalLead + 2.dp, top = 3.dp, end = 2.dp, bottom = 1.dp),
                ) {
                    MathNodeView(node.radicand, textColor, fontSizeSp)
                }
            }
        }

        is MathNode.Scripts -> {
            val scriptSize = (fontSizeSp * 0.70f).coerceAtLeast(10f)
            val rowAlign = when {
                node.sup != null && node.sub == null -> Alignment.Bottom
                node.sub != null && node.sup == null -> Alignment.Top
                else -> Alignment.CenterVertically
            }
            Row(verticalAlignment = rowAlign) {
                MathNodeView(node.base, textColor, fontSizeSp)
                when {
                    node.sup != null && node.sub != null -> {
                        Column(
                            verticalArrangement = Arrangement.spacedBy(1.dp),
                            modifier = Modifier.padding(start = 1.dp),
                        ) {
                            MathNodeView(node.sup, textColor, scriptSize)
                            MathNodeView(node.sub, textColor, scriptSize)
                        }
                    }
                    node.sup != null -> {
                        Box(modifier = Modifier.padding(start = 1.dp, bottom = (fontSizeSp * 0.55f).dp)) {
                            MathNodeView(node.sup, textColor, scriptSize)
                        }
                    }
                    node.sub != null -> {
                        Box(modifier = Modifier.padding(start = 1.dp, top = (fontSizeSp * 0.55f).dp)) {
                            MathNodeView(node.sub, textColor, scriptSize)
                        }
                    }
                }
            }
        }

        is MathNode.BigOp -> {
            val limitSize = (fontSizeSp * 0.68f).coerceAtLeast(10f)
            val opSize = if (node.isWord) fontSizeSp else fontSizeSp * 1.45f
            if (node.limitsOnSide) {
                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    modifier = Modifier.padding(horizontal = 2.dp),
                ) {
                    Text(
                        text = node.symbol,
                        color = textColor,
                        fontSize = opSize.sp,
                        fontFamily = FontFamily.Serif,
                    )
                    if (node.sup != null || node.sub != null) {
                        Column(
                            verticalArrangement = Arrangement.spacedBy(2.dp),
                            modifier = Modifier.padding(start = 2.dp, end = 3.dp),
                        ) {
                            if (node.sup != null) {
                                MathNodeView(node.sup, textColor, limitSize)
                            }
                            if (node.sub != null) {
                                MathNodeView(node.sub, textColor, limitSize)
                            }
                        }
                    }
                }
            } else {
                Column(
                    horizontalAlignment = Alignment.CenterHorizontally,
                    modifier = Modifier.padding(horizontal = 3.dp),
                ) {
                    if (node.sup != null) {
                        MathNodeView(node.sup, textColor, limitSize)
                    }
                    Text(
                        text = node.symbol,
                        color = textColor,
                        fontSize = opSize.sp,
                        lineHeight = (opSize * 1.05f).sp,
                        fontFamily = FontFamily.Serif,
                    )
                    if (node.sub != null) {
                        MathNodeView(node.sub, textColor, limitSize)
                    }
                }
            }
        }

        is MathNode.Delimited -> {
            DelimitedBox(left = node.left, right = node.right, textColor = textColor) {
                MathNodeView(node.content, textColor, fontSizeSp)
            }
        }

        is MathNode.Matrix -> {
            val cellSize = if (node.rows.size >= 3) (fontSizeSp * 0.90f).coerceAtLeast(12f) else fontSizeSp
            DelimitedBox(left = node.leftDelim, right = node.rightDelim, textColor = textColor) {
                Column(
                    horizontalAlignment = if (node.alignColumnsLeft) Alignment.Start else Alignment.CenterHorizontally,
                    verticalArrangement = Arrangement.spacedBy(5.dp),
                    modifier = Modifier.padding(horizontal = 3.dp, vertical = 2.dp),
                ) {
                    for (row in node.rows) {
                        Row(
                            horizontalArrangement = Arrangement.spacedBy(12.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            for (cell in row) {
                                MathNodeView(cell, textColor, cellSize)
                            }
                        }
                    }
                }
            }
        }

        is MathNode.Accent -> {
            when (node.kind) {
                MathAccentKind.BAR -> {
                    Column(
                        horizontalAlignment = Alignment.CenterHorizontally,
                        modifier = Modifier.width(IntrinsicSize.Max),
                    ) {
                        Box(
                            modifier = Modifier
                                .fillMaxWidth()
                                .padding(bottom = 1.dp)
                                .height(1.dp)
                                .background(textColor),
                        )
                        MathNodeView(node.body, textColor, fontSizeSp)
                    }
                }
                MathAccentKind.UNDERLINE -> {
                    Column(
                        horizontalAlignment = Alignment.CenterHorizontally,
                        modifier = Modifier.width(IntrinsicSize.Max),
                    ) {
                        MathNodeView(node.body, textColor, fontSizeSp)
                        Box(
                            modifier = Modifier
                                .fillMaxWidth()
                                .padding(top = 1.dp)
                                .height(1.dp)
                                .background(textColor),
                        )
                    }
                }
                else -> {
                    val mark = when (node.kind) {
                        MathAccentKind.VEC -> "→"
                        MathAccentKind.OVER_LEFT_ARROW -> "←"
                        MathAccentKind.HAT -> "ˆ"
                        MathAccentKind.TILDE -> "˜"
                        MathAccentKind.DOT -> "˙"
                        MathAccentKind.DDOT -> "¨"
                        else -> ""
                    }
                    val markSize = (fontSizeSp * 0.65f).coerceAtLeast(9.5f)
                    Column(horizontalAlignment = Alignment.CenterHorizontally) {
                        Text(
                            text = mark,
                            color = textColor,
                            fontSize = markSize.sp,
                            lineHeight = (markSize * 0.85f).sp,
                            fontFamily = FontFamily.Serif,
                        )
                        MathNodeView(node.body, textColor, fontSizeSp)
                    }
                }
            }
        }

        is MathNode.Boxed -> {
            Box(
                modifier = Modifier
                    .border(1.dp, textColor.copy(alpha = 0.75f), RoundedCornerShape(4.dp))
                    .padding(horizontal = 6.dp, vertical = 3.dp),
            ) {
                MathNodeView(node.content, textColor, fontSizeSp)
            }
        }

        is MathNode.Space -> {
            if (node.em > 0f) {
                Spacer(Modifier.width((node.em * fontSizeSp * 0.62f).dp))
            }
        }
    }
}

@Composable
private fun DelimitedBox(
    left: String,
    right: String,
    textColor: Color,
    content: @Composable () -> Unit,
) {
    val leftPad = delimiterPaddingDp(left)
    val rightPad = delimiterPaddingDp(right)
    Box(
        contentAlignment = Alignment.Center,
        modifier = Modifier
            .drawBehind {
                val strokeW = 1.25.dp.toPx()
                if (left.isNotEmpty()) {
                    drawDelimiterGlyph(left, 0f, leftPad.toPx(), size.height, textColor, strokeW)
                }
                if (right.isNotEmpty()) {
                    drawDelimiterGlyph(right, size.width - rightPad.toPx(), size.width, size.height, textColor, strokeW)
                }
            }
            .padding(start = leftPad, end = rightPad),
    ) {
        content()
    }
}

private fun delimiterPaddingDp(delim: String) = when (delim) {
    "" -> 0.dp
    "|" -> 6.dp
    "‖" -> 9.dp
    "{", "}" -> 10.dp
    else -> 8.dp
}

private fun DrawScope.drawDelimiterGlyph(
    delim: String,
    x0: Float,
    x1: Float,
    height: Float,
    color: Color,
    strokeW: Float,
) {
    val padX = strokeW * 1.1f
    val lx = x0 + padX
    val rx = x1 - padX
    val mx = (x0 + x1) * 0.5f
    val top = strokeW
    val bot = (height - strokeW).coerceAtLeast(top + 2f)
    val midY = (top + bot) * 0.5f
    val style = Stroke(width = strokeW, cap = StrokeCap.Round, join = StrokeJoin.Round)

    when (delim) {
        "(" -> {
            val path = Path().apply {
                moveTo(rx, top)
                quadraticTo(lx - (rx - lx) * 0.25f, midY, rx, bot)
            }
            drawPath(path, color, style = style)
        }
        ")" -> {
            val path = Path().apply {
                moveTo(lx, top)
                quadraticTo(rx + (rx - lx) * 0.25f, midY, lx, bot)
            }
            drawPath(path, color, style = style)
        }
        "[" -> {
            val path = Path().apply {
                moveTo(rx, top)
                lineTo(lx, top)
                lineTo(lx, bot)
                lineTo(rx, bot)
            }
            drawPath(path, color, style = style)
        }
        "]" -> {
            val path = Path().apply {
                moveTo(lx, top)
                lineTo(rx, top)
                lineTo(rx, bot)
                lineTo(lx, bot)
            }
            drawPath(path, color, style = style)
        }
        "{" -> {
            val quarterH = (bot - top) * 0.25f
            val path = Path().apply {
                moveTo(rx, top)
                cubicTo(mx, top, mx, midY - quarterH, mx, midY - strokeW * 1.5f)
                quadraticTo(mx, midY, lx, midY)
                quadraticTo(mx, midY, mx, midY + strokeW * 1.5f)
                cubicTo(mx, midY + quarterH, mx, bot, rx, bot)
            }
            drawPath(path, color, style = style)
        }
        "}" -> {
            val quarterH = (bot - top) * 0.25f
            val path = Path().apply {
                moveTo(lx, top)
                cubicTo(mx, top, mx, midY - quarterH, mx, midY - strokeW * 1.5f)
                quadraticTo(mx, midY, rx, midY)
                quadraticTo(mx, midY, mx, midY + strokeW * 1.5f)
                cubicTo(mx, midY + quarterH, mx, bot, lx, bot)
            }
            drawPath(path, color, style = style)
        }
        "|" -> {
            drawLine(color, Offset(mx, top), Offset(mx, bot), strokeWidth = strokeW, cap = StrokeCap.Round)
        }
        "‖" -> {
            val gap = ((rx - lx) * 0.28f).coerceAtLeast(strokeW * 1.5f)
            drawLine(color, Offset(mx - gap, top), Offset(mx - gap, bot), strokeWidth = strokeW, cap = StrokeCap.Round)
            drawLine(color, Offset(mx + gap, top), Offset(mx + gap, bot), strokeWidth = strokeW, cap = StrokeCap.Round)
        }
        "⟨" -> {
            val path = Path().apply {
                moveTo(rx, top)
                lineTo(lx, midY)
                lineTo(rx, bot)
            }
            drawPath(path, color, style = style)
        }
        "⟩" -> {
            val path = Path().apply {
                moveTo(lx, top)
                lineTo(rx, midY)
                lineTo(lx, bot)
            }
            drawPath(path, color, style = style)
        }
        "⌊" -> {
            val path = Path().apply {
                moveTo(lx, top)
                lineTo(lx, bot)
                lineTo(rx, bot)
            }
            drawPath(path, color, style = style)
        }
        "⌋" -> {
            val path = Path().apply {
                moveTo(rx, top)
                lineTo(rx, bot)
                lineTo(lx, bot)
            }
            drawPath(path, color, style = style)
        }
        "⌈" -> {
            val path = Path().apply {
                moveTo(rx, top)
                lineTo(lx, top)
                lineTo(lx, bot)
            }
            drawPath(path, color, style = style)
        }
        "⌉" -> {
            val path = Path().apply {
                moveTo(lx, top)
                lineTo(rx, top)
                lineTo(rx, bot)
            }
            drawPath(path, color, style = style)
        }
        "/" -> {
            drawLine(color, Offset(rx, top), Offset(lx, bot), strokeWidth = strokeW, cap = StrokeCap.Round)
        }
        "\\" -> {
            drawLine(color, Offset(lx, top), Offset(rx, bot), strokeWidth = strokeW, cap = StrokeCap.Round)
        }
    }
}

private data class ResolvedMathStyle(
    val text: String,
    val family: FontFamily,
    val weight: FontWeight,
    val style: FontStyle,
)

private fun resolveStyledText(node: MathNode.StyledText): ResolvedMathStyle = when (node.style) {
    MathTextStyle.NORMAL -> ResolvedMathStyle(node.text, FontFamily.SansSerif, FontWeight.Normal, FontStyle.Normal)
    MathTextStyle.ROMAN -> ResolvedMathStyle(node.text, FontFamily.Serif, FontWeight.Normal, FontStyle.Normal)
    MathTextStyle.BOLD -> ResolvedMathStyle(node.text, FontFamily.Serif, FontWeight.Bold, FontStyle.Normal)
    MathTextStyle.ITALIC -> ResolvedMathStyle(node.text, FontFamily.Serif, FontWeight.Normal, FontStyle.Italic)
    MathTextStyle.BLACKBOARD -> ResolvedMathStyle(
        LatexSymbols.toBlackboard(node.text),
        FontFamily.Serif,
        FontWeight.Normal,
        FontStyle.Normal,
    )
    MathTextStyle.CALLIGRAPHIC -> ResolvedMathStyle(
        LatexSymbols.toCalligraphic(node.text),
        FontFamily.Serif,
        FontWeight.Normal,
        FontStyle.Italic,
    )
    MathTextStyle.MONOSPACE -> ResolvedMathStyle(node.text, FontFamily.Monospace, FontWeight.Normal, FontStyle.Normal)
    MathTextStyle.SANS -> ResolvedMathStyle(node.text, FontFamily.SansSerif, FontWeight.Normal, FontStyle.Normal)
}

private val OPENING_MATH_DELIMITERS = setOf("(", "[", "{", "⟨", "⌊", "⌈")

private fun isUnaryPosition(prev: MathNode?): Boolean = when (prev) {
    null -> true
    is MathNode.Operator -> true
    is MathNode.Symbol -> prev.text in OPENING_MATH_DELIMITERS
    else -> false
}

// ---------------------------------------------------------------------------
// 4. Inline Math AnnotatedString Renderer
// ---------------------------------------------------------------------------

/**
 * Converts an inline LaTeX expression into a styled [AnnotatedString] that
 * flows inline with surrounding CJK/Latin text at [baseFontSize] without
 * clipping or inflating line height.
 */
fun renderInlineMathAnnotated(
    latex: String,
    baseColor: Color,
    baseFontSize: TextUnit,
): AnnotatedString {
    val ast = LatexParser.parse(latex)
    val baseSp = if (baseFontSize.isSp) baseFontSize.value else 15.5f
    return buildAnnotatedString {
        appendInlineMathNode(
            node = ast,
            baseColor = baseColor,
            fontSizeSp = baseSp,
            baselineShift = null,
        )
    }
}

private fun AnnotatedString.Builder.appendInlineMathNode(
    node: MathNode,
    baseColor: Color,
    fontSizeSp: Float,
    baselineShift: BaselineShift?,
) {
    val baseStyle = SpanStyle(
        color = baseColor,
        fontSize = fontSizeSp.sp,
        fontFamily = FontFamily.Serif,
        baselineShift = baselineShift,
    )

    when (node) {
        is MathNode.Row -> {
            node.children.forEachIndexed { idx, child ->
                val prev = if (idx > 0) node.children[idx - 1] else null
                val isUnarySign = child is MathNode.Operator &&
                    (child.text == "−" || child.text == "+") &&
                    isUnaryPosition(prev)
                if (isUnarySign) {
                    pushStyle(baseStyle)
                    append(child.text)
                    pop()
                } else {
                    appendInlineMathNode(child, baseColor, fontSizeSp, baselineShift)
                }
            }
        }

        is MathNode.Variable -> {
            pushStyle(baseStyle.copy(fontStyle = FontStyle.Italic))
            append(node.text)
            pop()
        }

        is MathNode.NumberLit -> {
            pushStyle(baseStyle)
            append(node.text)
            pop()
        }

        is MathNode.Operator -> {
            pushStyle(baseStyle)
            val useSpaces = node.spaced && baselineShift == null
            if (useSpaces) {
                append(" ")
                append(node.text)
                append(" ")
            } else {
                append(node.text)
                if (!node.spaced && (node.text == "," || node.text == ";") && baselineShift == null) {
                    append(" ")
                }
            }
            pop()
        }

        is MathNode.Symbol -> {
            pushStyle(baseStyle.copy(fontStyle = if (node.italic) FontStyle.Italic else FontStyle.Normal))
            append(node.text)
            pop()
        }

        is MathNode.FuncName -> {
            pushStyle(baseStyle)
            append(node.name)
            append("\u2009")
            pop()
        }

        is MathNode.StyledText -> {
            val resolved = resolveStyledText(node)
            pushStyle(
                SpanStyle(
                    color = baseColor,
                    fontSize = fontSizeSp.sp,
                    fontFamily = resolved.family,
                    fontWeight = resolved.weight,
                    fontStyle = resolved.style,
                    baselineShift = baselineShift,
                ),
            )
            append(resolved.text)
            pop()
        }

        is MathNode.Frac -> {
            val wrapNum = !isSimpleInlineAtom(node.numerator)
            val wrapDen = !isSimpleInlineAtom(node.denominator)
            if (wrapNum) {
                pushStyle(baseStyle)
                append("(")
                pop()
            }
            appendInlineMathNode(node.numerator, baseColor, fontSizeSp, baselineShift)
            if (wrapNum) {
                pushStyle(baseStyle)
                append(")")
                pop()
            }
            pushStyle(baseStyle)
            append("/")
            pop()
            if (wrapDen) {
                pushStyle(baseStyle)
                append("(")
                pop()
            }
            appendInlineMathNode(node.denominator, baseColor, fontSizeSp, baselineShift)
            if (wrapDen) {
                pushStyle(baseStyle)
                append(")")
                pop()
            }
        }

        is MathNode.Binom -> {
            pushStyle(baseStyle)
            append("C(")
            pop()
            appendInlineMathNode(node.top, baseColor, fontSizeSp, baselineShift)
            pushStyle(baseStyle)
            append(", ")
            pop()
            appendInlineMathNode(node.bottom, baseColor, fontSizeSp, baselineShift)
            pushStyle(baseStyle)
            append(")")
            pop()
        }

        is MathNode.Sqrt -> {
            if (node.index != null) {
                val idxSize = (fontSizeSp * 0.70f).coerceAtLeast(9f)
                appendInlineMathNode(node.index, baseColor, idxSize, BaselineShift.Superscript)
            }
            pushStyle(baseStyle)
            append("√")
            pop()
            val simple = isSimpleInlineAtom(node.radicand)
            if (!simple) {
                pushStyle(baseStyle)
                append("(")
                pop()
            }
            appendInlineMathNode(node.radicand, baseColor, fontSizeSp, baselineShift)
            if (!simple) {
                pushStyle(baseStyle)
                append(")")
                pop()
            }
        }

        is MathNode.Scripts -> {
            appendInlineMathNode(node.base, baseColor, fontSizeSp, baselineShift)
            val scriptSize = (fontSizeSp * 0.74f).coerceAtLeast(9.5f)
            if (node.sub != null) {
                appendInlineMathNode(node.sub, baseColor, scriptSize, BaselineShift.Subscript)
            }
            if (node.sup != null) {
                appendInlineMathNode(node.sup, baseColor, scriptSize, BaselineShift.Superscript)
            }
        }

        is MathNode.BigOp -> {
            pushStyle(baseStyle)
            append(node.symbol)
            pop()
            val scriptSize = (fontSizeSp * 0.72f).coerceAtLeast(9.5f)
            if (node.sub != null) {
                appendInlineMathNode(node.sub, baseColor, scriptSize, BaselineShift.Subscript)
            }
            if (node.sup != null) {
                appendInlineMathNode(node.sup, baseColor, scriptSize, BaselineShift.Superscript)
            }
            if (node.isWord) {
                pushStyle(baseStyle)
                append("\u2009")
                pop()
            }
        }

        is MathNode.Delimited -> {
            if (node.left.isNotEmpty()) {
                pushStyle(baseStyle)
                append(node.left)
                pop()
            }
            appendInlineMathNode(node.content, baseColor, fontSizeSp, baselineShift)
            if (node.right.isNotEmpty()) {
                pushStyle(baseStyle)
                append(node.right)
                pop()
            }
        }

        is MathNode.Matrix -> {
            if (node.leftDelim.isNotEmpty()) {
                pushStyle(baseStyle)
                append(node.leftDelim)
                pop()
            }
            node.rows.forEachIndexed { rIdx, row ->
                if (rIdx > 0) {
                    pushStyle(baseStyle)
                    append("; ")
                    pop()
                }
                row.forEachIndexed { cIdx, cell ->
                    if (cIdx > 0) {
                        pushStyle(baseStyle)
                        append(if (node.alignColumnsLeft) " " else ", ")
                        pop()
                    }
                    appendInlineMathNode(cell, baseColor, fontSizeSp, baselineShift)
                }
            }
            if (node.rightDelim.isNotEmpty()) {
                pushStyle(baseStyle)
                append(node.rightDelim)
                pop()
            }
        }

        is MathNode.Accent -> {
            if (node.kind == MathAccentKind.UNDERLINE) {
                pushStyle(baseStyle.copy(textDecoration = TextDecoration.Underline))
                appendInlineMathNode(node.body, baseColor, fontSizeSp, baselineShift)
                pop()
            } else {
                val combining = when (node.kind) {
                    MathAccentKind.VEC -> "\u20D7"
                    MathAccentKind.OVER_LEFT_ARROW -> "\u20D6"
                    MathAccentKind.HAT -> "\u0302"
                    MathAccentKind.BAR -> "\u0304"
                    MathAccentKind.TILDE -> "\u0303"
                    MathAccentKind.DOT -> "\u0307"
                    MathAccentKind.DDOT -> "\u0308"
                    MathAccentKind.UNDERLINE -> ""
                }
                appendInlineMathNode(node.body, baseColor, fontSizeSp, baselineShift)
                if (combining.isNotEmpty()) {
                    pushStyle(baseStyle)
                    append(combining)
                    pop()
                }
            }
        }

        is MathNode.Boxed -> {
            pushStyle(baseStyle)
            append("[")
            pop()
            appendInlineMathNode(node.content, baseColor, fontSizeSp, baselineShift)
            pushStyle(baseStyle)
            append("]")
            pop()
        }

        is MathNode.Space -> {
            if (node.em > 0f) {
                pushStyle(baseStyle)
                append(if (node.em >= 0.8f) "  " else "\u2009")
                pop()
            }
        }
    }
}

private fun isSimpleInlineAtom(node: MathNode): Boolean = when (node) {
    is MathNode.Variable,
    is MathNode.NumberLit,
    is MathNode.Symbol,
    is MathNode.StyledText,
    is MathNode.Accent,
    -> true
    is MathNode.Scripts -> isSimpleInlineAtom(node.base)
    is MathNode.Row -> node.children.size == 1 && isSimpleInlineAtom(node.children[0])
    else -> false
}

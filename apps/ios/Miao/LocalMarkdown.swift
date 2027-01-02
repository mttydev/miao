import MarkdownUI
import SwiftUI
import UIKit

/// Assistant output rendered as Markdown with fenced code blocks.
///
/// MarkdownUI parses per rendered value and paints with SwiftUI primitives; the
/// enclosing `LazyVStack` only builds visible rows, so a long transcript does not
/// pay for paragraphs that are off screen.
struct LocalMarkdown: View, Equatable {
    let text: String
    var isStreaming: Bool = false

    static func == (lhs: Self, rhs: Self) -> Bool {
        lhs.text == rhs.text && lhs.isStreaming == rhs.isStreaming
    }

    var body: some View {
        if isStreaming {
            let split = Self.splitForStreaming(text)
            let tailChunks = split.liveTail.isEmpty
                ? []
                : Self.splitMarkdownChunks(Self.sanitizeSingleTildes(split.liveTail))
            VStack(alignment: .leading, spacing: 10) {
                ForEach(Array(split.settledChunks.enumerated()), id: \.offset) { _, chunk in
                    MarkdownChunkView(text: chunk).equatable()
                }
                ForEach(Array(tailChunks.enumerated()), id: \.offset) { _, chunk in
                    MarkdownChunkView(text: chunk).equatable()
                }
            }
        } else {
            let sanitized = Self.sanitizeSingleTildes(text)
            let chunks = Self.splitMarkdownChunks(sanitized)
            if chunks.count <= 1 {
                MarkdownChunkView(text: chunks.first ?? sanitized).equatable()
            } else {
                VStack(alignment: .leading, spacing: 10) {
                    ForEach(Array(chunks.enumerated()), id: \.offset) { _, chunk in
                        MarkdownChunkView(text: chunk).equatable()
                    }
                }
            }
        }
    }

    /// Splits an actively streaming Markdown buffer into **immutable, append-only**
    /// ~600-char settled chunks plus a single non-empty growing `liveTail`.
    /// Because a chunk is only promoted once it reaches `targetChunkChars` at a safe
    /// boundary (outside fences, display math, and tables) with non-empty text after
    /// it, `settledChunks` never mutates on short dialogue `\n\n` breaks and the tail
    /// row never flashes out/in — eliminating `UICollectionView` row-height jitter.
    nonisolated static func splitForStreaming(
        _ input: String,
        targetChunkChars: Int = 600,
        hardLineBreakChars: Int = 900
    ) -> (settledChunks: [String], liveTail: String) {
        guard input.count > targetChunkChars else {
            return ([], input)
        }
        let lines = input.split(separator: "\n", omittingEmptySubsequences: false).map(String.init)
        var settled: [String] = []
        var buffer: [String] = []
        var bufferChars = 0
        var activeFenceChar: Character?
        var activeFenceCount = 0
        var activeMathDelimiter: String?

        func hasRemainingContent(after idx: Int) -> Bool {
            guard idx + 1 < lines.count else { return false }
            for j in (idx + 1)..<lines.count {
                if !lines[j].trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                    return true
                }
            }
            return false
        }

        for idx in lines.indices {
            let line = lines[idx]
            let strippedIndent = line.drop(while: { $0 == " " })
            let indentCount = line.count - strippedIndent.count
            var isOpeningFence = false
            var nextFenceChar = activeFenceChar
            var nextFenceCount = activeFenceCount

            if indentCount <= 3, let first = strippedIndent.first, first == "`" || first == "~" {
                let runCount = strippedIndent.prefix(while: { $0 == first }).count
                if runCount >= 3 {
                    if let current = activeFenceChar {
                        let rest = strippedIndent.dropFirst(runCount).trimmingCharacters(in: .whitespacesAndNewlines)
                        if first == current && runCount >= activeFenceCount && rest.isEmpty {
                            nextFenceChar = nil
                            nextFenceCount = 0
                        }
                    } else {
                        let info = strippedIndent.dropFirst(runCount)
                        if first == "~" || !info.contains("`") {
                            isOpeningFence = true
                            nextFenceChar = first
                            nextFenceCount = runCount
                        }
                    }
                }
            }

            let inMathBeforeLine = activeMathDelimiter != nil
            var nextMathDelimiter = activeMathDelimiter
            if activeFenceChar == nil && !isOpeningFence {
                updateDisplayMathState(for: line, activeDelimiter: &nextMathDelimiter)
            }
            let inDisplayMath = inMathBeforeLine || nextMathDelimiter != nil

            let trimmed = line.trimmingCharacters(in: .whitespaces)
            let isBlank = trimmed.isEmpty
            let isTableLine = trimmed.hasPrefix("|")
            let nextIsTable = (idx + 1 < lines.count) && lines[idx + 1].trimmingCharacters(in: .whitespaces).hasPrefix("|")
            let prevIsTable = !buffer.isEmpty && (buffer.last?.trimmingCharacters(in: .whitespaces).hasPrefix("|") ?? false)

            if activeFenceChar == nil && !isOpeningFence && !inDisplayMath && isBlank
                && !nextIsTable && !prevIsTable && bufferChars >= targetChunkChars && hasRemainingContent(after: idx) {
                let joined = buffer.joined(separator: "\n").trimmingCharacters(in: .whitespacesAndNewlines)
                if !joined.isEmpty {
                    settled.append(sanitizeSingleTildes(joined))
                }
                buffer.removeAll(keepingCapacity: true)
                bufferChars = 0
                activeMathDelimiter = nextMathDelimiter
                continue
            }

            if activeFenceChar == nil && !isOpeningFence && !inDisplayMath && !isTableLine
                && !prevIsTable && bufferChars >= hardLineBreakChars {
                let joined = buffer.joined(separator: "\n").trimmingCharacters(in: .whitespacesAndNewlines)
                if !joined.isEmpty {
                    settled.append(sanitizeSingleTildes(joined))
                }
                buffer.removeAll(keepingCapacity: true)
                bufferChars = 0
            }

            buffer.append(line)
            bufferChars += line.count + 1
            activeFenceChar = nextFenceChar
            activeFenceCount = nextFenceCount
            activeMathDelimiter = nextMathDelimiter
        }

        let liveTail = buffer.joined(separator: "\n").trimmingCharacters(in: .newlines)
        return (settled, liveTail)
    }

    /// Splits long Markdown replies into bounded ~600–1400-char chunks so every
    /// `UICollectionViewCell` / `MarkdownUI` backing layer stays well below iOS's
    /// 8192px Metal texture limit—even for single-newline Chinese novels, long
    /// fenced code blocks, or walls of text with no newlines.
    nonisolated static func splitMarkdownChunks(
        _ input: String,
        targetChunkChars: Int = 600,
        hardLineBreakChars: Int = 900,
        hardCharLimit: Int = 1400
    ) -> [String] {
        guard input.count > targetChunkChars else { return [input] }
        let lines = input.split(separator: "\n", omittingEmptySubsequences: false).map(String.init)
        var chunks: [String] = []
        var buffer: [String] = []
        var bufferChars = 0
        var activeFenceChar: Character?
        var activeFenceCount = 0
        var activeFenceOpenLine: String?
        var activeMathDelimiter: String?

        func flushBuffer() {
            let joined = buffer.joined(separator: "\n").trimmingCharacters(in: .whitespacesAndNewlines)
            if !joined.isEmpty {
                chunks.append(joined)
            }
            buffer.removeAll(keepingCapacity: true)
            bufferChars = 0
        }

        for idx in lines.indices {
            let line = lines[idx]
            let strippedIndent = line.drop(while: { $0 == " " })
            let indentCount = line.count - strippedIndent.count
            var isClosingFence = false
            var isOpeningFence = false
            var nextFenceChar = activeFenceChar
            var nextFenceCount = activeFenceCount
            var nextFenceOpenLine = activeFenceOpenLine

            if indentCount <= 3, let first = strippedIndent.first, first == "`" || first == "~" {
                let runCount = strippedIndent.prefix(while: { $0 == first }).count
                if runCount >= 3 {
                    if let current = activeFenceChar {
                        let rest = strippedIndent.dropFirst(runCount).trimmingCharacters(in: .whitespacesAndNewlines)
                        if first == current && runCount >= activeFenceCount && rest.isEmpty {
                            isClosingFence = true
                            nextFenceChar = nil
                            nextFenceCount = 0
                            nextFenceOpenLine = nil
                        }
                    } else {
                        let info = strippedIndent.dropFirst(runCount)
                        if first == "~" || !info.contains("`") {
                            isOpeningFence = true
                            nextFenceChar = first
                            nextFenceCount = runCount
                            nextFenceOpenLine = line
                        }
                    }
                }
            }

            let inMathBeforeLine = activeMathDelimiter != nil
            var nextMathDelimiter = activeMathDelimiter
            if activeFenceChar == nil && !isOpeningFence {
                updateDisplayMathState(for: line, activeDelimiter: &nextMathDelimiter)
            }
            let inDisplayMath = inMathBeforeLine || nextMathDelimiter != nil

            let trimmed = line.trimmingCharacters(in: .whitespaces)
            let isBlank = trimmed.isEmpty
            let isTableLine = trimmed.hasPrefix("|")
            let nextIsTable = (idx + 1 < lines.count) && lines[idx + 1].trimmingCharacters(in: .whitespaces).hasPrefix("|")
            let prevIsTable = !buffer.isEmpty && (buffer.last?.trimmingCharacters(in: .whitespaces).hasPrefix("|") ?? false)

            // 1) Preferred split: blank line outside fences, display math, and tables once past target size.
            if activeFenceChar == nil && !isOpeningFence && !inDisplayMath && isBlank && !nextIsTable && !prevIsTable && bufferChars >= targetChunkChars {
                flushBuffer()
                activeMathDelimiter = nextMathDelimiter
                continue
            }

            // 2) Fallback split for single-newline prose (e.g. Chinese novels without blank lines):
            // split cleanly between lines outside fences, display math, and tables.
            if activeFenceChar == nil && !isOpeningFence && !inDisplayMath && !isTableLine && !prevIsTable && bufferChars >= hardLineBreakChars {
                flushBuffer()
            }

            // 3) Hard cap inside oversized fenced code blocks: close fence, flush, reopen fence.
            if let fenceChar = activeFenceChar, !isClosingFence, bufferChars >= hardCharLimit {
                buffer.append(String(repeating: fenceChar, count: activeFenceCount))
                flushBuffer()
                if let reopen = activeFenceOpenLine {
                    buffer.append(reopen)
                    bufferChars = reopen.count + 1
                }
            }

            // 4) Single ultra-long prose line with no newlines: split on sentence punctuation.
            if activeFenceChar == nil && !isOpeningFence && !inDisplayMath && !isTableLine && line.count > hardCharLimit {
                if !buffer.isEmpty {
                    flushBuffer()
                }
                let pieces = splitLongLine(line, targetChars: targetChunkChars, hardLimit: hardCharLimit)
                chunks.append(contentsOf: pieces)
                activeFenceChar = nextFenceChar
                activeFenceCount = nextFenceCount
                activeFenceOpenLine = nextFenceOpenLine
                activeMathDelimiter = nextMathDelimiter
                continue
            }

            buffer.append(line)
            bufferChars += line.count + 1
            activeFenceChar = nextFenceChar
            activeFenceCount = nextFenceCount
            activeFenceOpenLine = nextFenceOpenLine
            activeMathDelimiter = nextMathDelimiter
        }

        flushBuffer()
        return chunks.isEmpty ? [input] : chunks
    }

    /// Splits plain text (long user messages or actively streaming live tails)
    /// into bounded chunks so no single SwiftUI `Text` exceeds iOS backing limits.
    nonisolated static func splitPlainTextChunks(
        _ input: String,
        targetChunkChars: Int = 650,
        hardCharLimit: Int = 1000
    ) -> [String] {
        guard input.count > hardCharLimit else { return [input] }
        let lines = input.split(separator: "\n", omittingEmptySubsequences: false).map(String.init)
        var chunks: [String] = []
        var buffer: [String] = []
        var bufferChars = 0

        func flushBuffer() {
            let joined = buffer.joined(separator: "\n")
            if !joined.isEmpty {
                chunks.append(joined)
            }
            buffer.removeAll(keepingCapacity: true)
            bufferChars = 0
        }

        for line in lines {
            let isBlank = line.trimmingCharacters(in: .whitespaces).isEmpty
            if isBlank && bufferChars >= targetChunkChars {
                flushBuffer()
                continue
            }
            if bufferChars >= hardCharLimit {
                flushBuffer()
            }
            if line.count > hardCharLimit {
                if !buffer.isEmpty { flushBuffer() }
                chunks.append(contentsOf: splitLongLine(line, targetChars: targetChunkChars, hardLimit: hardCharLimit))
                continue
            }
            buffer.append(line)
            bufferChars += line.count + 1
        }
        flushBuffer()
        return chunks.isEmpty ? [input] : chunks
    }

    private nonisolated static func splitLongLine(_ line: String, targetChars: Int, hardLimit: Int) -> [String] {
        guard line.count > hardLimit else { return [line] }
        let chars = Array(line)
        var pieces: [String] = []
        var start = 0
        let sentenceBreaks: Set<Character> = ["。", "！", "？", "；", ".", "!", "?", ";"]
        let softBreaks: Set<Character> = ["，", "、", ",", " ", "\t"]

        while start < chars.count {
            let remaining = chars.count - start
            if remaining <= hardLimit {
                let tail = String(chars[start..<chars.count]).trimmingCharacters(in: .whitespaces)
                if !tail.isEmpty { pieces.append(tail) }
                break
            }
            let minSplit = min(chars.count, start + max(200, targetChars / 2))
            let maxSplit = min(chars.count, start + hardLimit)
            var chosen: Int?
            for i in stride(from: maxSplit - 1, through: minSplit, by: -1) {
                if sentenceBreaks.contains(chars[i]) {
                    chosen = i + 1
                    break
                }
            }
            if chosen == nil {
                for i in stride(from: maxSplit - 1, through: minSplit, by: -1) {
                    if softBreaks.contains(chars[i]) {
                        chosen = i + 1
                        break
                    }
                }
            }
            let end = chosen ?? maxSplit
            let piece = String(chars[start..<end]).trimmingCharacters(in: .whitespaces)
            if !piece.isEmpty { pieces.append(piece) }
            start = end
        }
        return pieces.isEmpty ? [line] : pieces
    }

    /// Escapes lone ASCII `~` outside fenced code blocks and inline code spans
    /// so cmark-gfm does not turn numeric ranges like `8~10 ... 30~50` into
    /// strikethrough, while preserving standard double-tilde `~~strike~~`.
    nonisolated static func sanitizeSingleTildes(_ input: String) -> String {
        guard input.contains("~") else { return input }
        let lines = input.split(separator: "\n", omittingEmptySubsequences: false)
        var output: [String] = []
        output.reserveCapacity(lines.count)

        var activeFenceChar: Character?
        var activeFenceCount = 0
        var activeMathDelimiter: String?

        for rawLine in lines {
            let line = String(rawLine)
            let strippedIndent = line.drop(while: { $0 == " " })
            let indentCount = line.count - strippedIndent.count
            if indentCount <= 3, let first = strippedIndent.first, first == "`" || first == "~" {
                let runCount = strippedIndent.prefix(while: { $0 == first }).count
                if runCount >= 3 {
                    if let current = activeFenceChar {
                        let rest = strippedIndent.dropFirst(runCount).trimmingCharacters(in: .whitespacesAndNewlines)
                        if first == current && runCount >= activeFenceCount && rest.isEmpty {
                            activeFenceChar = nil
                            activeFenceCount = 0
                        }
                        output.append(line)
                        continue
                    } else {
                        let info = strippedIndent.dropFirst(runCount)
                        if first == "~" || !info.contains("`") {
                            activeFenceChar = first
                            activeFenceCount = runCount
                            output.append(line)
                            continue
                        }
                    }
                }
            }

            let wasInMath = activeMathDelimiter != nil
            if activeFenceChar == nil {
                updateDisplayMathState(for: line, activeDelimiter: &activeMathDelimiter)
            }
            if activeFenceChar != nil || wasInMath || activeMathDelimiter != nil || !line.contains("~") {
                output.append(line)
                continue
            }

            output.append(escapeSingleTildesInLine(line))
        }

        return output.joined(separator: "\n")
    }

    private nonisolated static func updateDisplayMathState(for line: String, activeDelimiter: inout String?) {
        guard line.contains("\\[") || line.contains("\\]") || line.contains("$$") else { return }
        let chars = Array(line)
        let n = chars.count
        var i = 0
        var inlineTicks = 0
        while i < n {
            let ch = chars[i]
            if ch == "`" {
                var j = i
                while j < n && chars[j] == "`" { j += 1 }
                let run = j - i
                if inlineTicks == 0 {
                    inlineTicks = run
                } else if run == inlineTicks {
                    inlineTicks = 0
                }
                i = j
                continue
            }
            if inlineTicks > 0 {
                i += 1
                continue
            }
            if activeDelimiter == nil {
                if ch == "\\" && i + 1 < n && chars[i + 1] == "[" {
                    activeDelimiter = "\\]"
                    i += 2
                    continue
                }
                if ch == "$" && i + 1 < n && chars[i + 1] == "$" && (i == 0 || chars[i - 1] != "\\") {
                    activeDelimiter = "$$"
                    i += 2
                    continue
                }
            } else if activeDelimiter == "\\]" {
                if ch == "\\" && i + 1 < n && chars[i + 1] == "]" {
                    activeDelimiter = nil
                    i += 2
                    continue
                }
            } else if activeDelimiter == "$$" {
                if ch == "$" && i + 1 < n && chars[i + 1] == "$" && (i == 0 || chars[i - 1] != "\\") {
                    activeDelimiter = nil
                    i += 2
                    continue
                }
            }
            i += 1
        }
    }

    private nonisolated static func escapeSingleTildesInLine(_ line: String) -> String {
        let chars = Array(line)
        var result = ""
        result.reserveCapacity(line.count + 4)
        var i = 0
        var inlineCodeTicks = 0

        while i < chars.count {
            let ch = chars[i]
            if ch == "`" {
                var j = i
                while j < chars.count && chars[j] == "`" { j += 1 }
                let run = j - i
                if inlineCodeTicks == 0 {
                    var k = j
                    var matched = false
                    while k < chars.count {
                        if chars[k] == "`" {
                            var m = k
                            while m < chars.count && chars[m] == "`" { m += 1 }
                            if m - k == run {
                                matched = true
                                break
                            }
                            k = m
                        } else {
                            k += 1
                        }
                    }
                    if matched { inlineCodeTicks = run }
                } else if run == inlineCodeTicks {
                    inlineCodeTicks = 0
                }
                result.append(contentsOf: chars[i..<j])
                i = j
                continue
            }

            if inlineCodeTicks > 0 {
                result.append(ch)
                i += 1
                continue
            }

            if ch == "\\" && i + 1 < chars.count {
                result.append(ch)
                result.append(chars[i + 1])
                i += 2
                continue
            }

            if ch == "~" {
                var j = i
                while j < chars.count && chars[j] == "~" { j += 1 }
                let run = j - i
                if run == 1 {
                    result.append("\\~")
                } else {
                    result.append(contentsOf: chars[i..<j])
                }
                i = j
                continue
            }

            result.append(ch)
            i += 1
        }
        return result
    }
    /// Returns `true` when a Markdown chunk consists of prose, headings,
    /// blockquotes, lists, inline code/links, and emphasis—safe to render
    /// directly in our always-selectable TextKit 2 `NativeMarkdownTextView`
    /// with zero view-swapping or scroll jump on double-tap.
    nonisolated static func canRenderNatively(_ text: String) -> Bool {
        if MathMarkdownParser.containsMathSyntax(text) { return false }
        if text.contains("```") || text.contains("~~~") { return false }
        if text.contains("![") { return false }
        for line in text.split(separator: "\n", omittingEmptySubsequences: true) {
            let trimmed = line.drop(while: { $0 == " " || $0 == "\t" })
            if trimmed.hasPrefix("|") { return false }
        }
        return true
    }
}

/// Isolated `Equatable` Markdown block so SwiftUI skips `cmark-gfm` re-parsing
/// for every completed paragraph chunk while newer chunks stream below it.
/// Renders both display LaTeX (`\[...\]`, `$$...$$`) and inline LaTeX (`\(...\)`, `$...$`)
/// natively via `SwiftMath`.
struct MarkdownChunkView: View, Equatable {
    let text: String
    @Environment(\.colorScheme) private var colorScheme

    private static let theme: Theme = Theme.gitHub.text {
        BackgroundColor(nil)
        FontSize(16)
    }

    static func == (lhs: Self, rhs: Self) -> Bool {
        lhs.text == rhs.text
    }

    var body: some View {
        if !MathMarkdownParser.containsMathSyntax(text) {
            Markdown(text)
                .markdownTheme(Self.theme)
                .textSelection(.enabled)
                .fixedSize(horizontal: false, vertical: true)
        } else {
            let isDark = colorScheme == .dark
            let segments = MathMarkdownParser.splitSegments(text)
            VStack(alignment: .leading, spacing: 6) {
                ForEach(Array(segments.enumerated()), id: \.offset) { _, segment in
                    switch segment {
                    case .markdown(let md):
                        let processed = MathMarkdownParser.replaceInlineMathWithImageLinks(md)
                        Markdown(processed)
                            .markdownTheme(Self.theme)
                            .markdownInlineImageProvider(MiaoMathInlineImageProvider(isDark: isDark))
                            .markdownImageProvider(MiaoMathBlockImageProvider(isDark: isDark))
                            .textSelection(.enabled)
                            .fixedSize(horizontal: false, vertical: true)
                    case .displayMath(let latex):
                        DisplayMathView(latex: latex)
                    }
                }
            }
        }
    }
}

/// Bounded LRU cache for sanitized + chunked message strings so repeated SwiftUI
/// `body` evaluations on long chats never re-scan tens of thousands of characters.
@MainActor
final class MarkdownChunkCache {
    static let shared = MarkdownChunkCache()

    private var markdownEntries: [String: [String]] = [:]
    private var markdownOrder: [String] = []
    private var plainEntries: [String: [String]] = [:]
    private var plainOrder: [String] = []
    private let capacity = 512

    func markdownChunks(for rawText: String) -> [String] {
        if let cached = markdownEntries[rawText] {
            return cached
        }
        let sanitized = LocalMarkdown.sanitizeSingleTildes(rawText)
        let chunks = LocalMarkdown.splitMarkdownChunks(sanitized)
        markdownEntries[rawText] = chunks
        markdownOrder.append(rawText)
        if markdownOrder.count > capacity {
            let evicted = markdownOrder.removeFirst()
            markdownEntries.removeValue(forKey: evicted)
        }
        return chunks
    }

    func plainTextChunks(for rawText: String) -> [String] {
        if let cached = plainEntries[rawText] {
            return cached
        }
        let chunks = LocalMarkdown.splitPlainTextChunks(rawText)
        plainEntries[rawText] = chunks
        plainOrder.append(rawText)
        if plainOrder.count > capacity {
            let evicted = plainOrder.removeFirst()
            plainEntries.removeValue(forKey: evicted)
        }
        return chunks
    }
}

/// Position of a chunk cell inside a multi-cell chat bubble so adjacent `List`
/// cells connect seamlessly into one visual bubble without ever creating a tall
/// `CALayer` or exceeding iOS's Metal texture size limit.
enum BubbleSegmentPosition: Equatable {
    case single
    case top
    case middle
    case bottom

    static func position(at index: Int, count: Int) -> BubbleSegmentPosition {
        guard count > 1 else { return .single }
        if index == 0 { return .top }
        if index == count - 1 { return .bottom }
        return .middle
    }
}

struct AssistantBubbleSegmentBackground: ViewModifier {
    let position: BubbleSegmentPosition
    let isShortSingle: Bool

    func body(content: Content) -> some View {
        switch position {
        case .single:
            if isShortSingle {
                content
                    .padding(.leading, 18)
                    .padding(.trailing, 12)
                    .padding(.vertical, 12)
                    .background(
                        Color.secondary.opacity(0.10),
                        in: ChatBubbleShape(isFromCurrentUser: false)
                    )
            } else {
                content
                    .padding(.horizontal, 14)
                    .padding(.vertical, 12)
                    .background(
                        Color.secondary.opacity(0.10),
                        in: RoundedRectangle(cornerRadius: 18, style: .continuous)
                    )
            }
        case .top:
            content
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.horizontal, 14)
                .padding(.top, 12)
                .padding(.bottom, 5)
                .background(
                    Color.secondary.opacity(0.10),
                    in: UnevenRoundedRectangle(
                        topLeadingRadius: 18,
                        bottomLeadingRadius: 0,
                        bottomTrailingRadius: 0,
                        topTrailingRadius: 18,
                        style: .continuous
                    )
                )
        case .middle:
            content
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.horizontal, 14)
                .padding(.vertical, 5)
                .background(Color.secondary.opacity(0.10))
        case .bottom:
            content
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.horizontal, 14)
                .padding(.top, 5)
                .padding(.bottom, 12)
                .background(
                    Color.secondary.opacity(0.10),
                    in: UnevenRoundedRectangle(
                        topLeadingRadius: 0,
                        bottomLeadingRadius: 18,
                        bottomTrailingRadius: 18,
                        topTrailingRadius: 0,
                        style: .continuous
                    )
                )
        }
    }
}

struct UserBubbleSegmentBackground: ViewModifier {
    let position: BubbleSegmentPosition
    let isShortSingle: Bool
    var verticalPadding: CGFloat = 12

    func body(content: Content) -> some View {
        switch position {
        case .single:
            if isShortSingle {
                content
                    .padding(.leading, 12)
                    .padding(.trailing, 18)
                    .padding(.vertical, verticalPadding)
                    .background(Color.blue, in: ChatBubbleShape(isFromCurrentUser: true))
            } else {
                content
                    .padding(.horizontal, 14)
                    .padding(.vertical, verticalPadding)
                    .background(Color.blue, in: RoundedRectangle(cornerRadius: 18, style: .continuous))
            }
        case .top:
            content
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.horizontal, 14)
                .padding(.top, verticalPadding)
                .padding(.bottom, 5)
                .background(
                    Color.blue,
                    in: UnevenRoundedRectangle(
                        topLeadingRadius: 18,
                        bottomLeadingRadius: 0,
                        bottomTrailingRadius: 0,
                        topTrailingRadius: 18,
                        style: .continuous
                    )
                )
        case .middle:
            content
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.horizontal, 14)
                .padding(.vertical, 5)
                .background(Color.blue)
        case .bottom:
            content
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.horizontal, 14)
                .padding(.top, 5)
                .padding(.bottom, verticalPadding)
                .background(
                    Color.blue,
                    in: UnevenRoundedRectangle(
                        topLeadingRadius: 0,
                        bottomLeadingRadius: 18,
                        bottomTrailingRadius: 18,
                        topTrailingRadius: 0,
                        style: .continuous
                    )
                )
        }
    }
}

private struct TranscriptScrollBottomState: Equatable {
    let nearBottom: Bool
    let hasOverflowBelow: Bool
}

/// Native scroll interaction & bottom-proximity tracker for `List`-backed chat
/// transcripts. Uses iOS 18+'s zero-overhead `onScrollPhaseChange` and
/// `onScrollGeometryChange` (only fires on boolean flips), with a lightweight
/// drag fallback on iOS 17.
@MainActor
struct TranscriptScrollTrackingModifier: ViewModifier {
    let onDraggingChanged: (Bool) -> Void
    let onUserScrolledUp: () -> Void
    let onNearBottomChanged: (Bool) -> Void
    var onOverflowBelowChanged: ((Bool) -> Void)? = nil
    var onScrollIdle: (() -> Void)? = nil

    func body(content: Content) -> some View {
        if #available(iOS 18.0, *) {
            content
                .onScrollPhaseChange { _, newPhase in
                    onDraggingChanged(newPhase == .interacting || newPhase == .decelerating)
                    if newPhase == .idle {
                        onScrollIdle?()
                    }
                }
                .onScrollGeometryChange(for: TranscriptScrollBottomState.self) { geo in
                    guard geo.contentSize.height > 0 else {
                        return TranscriptScrollBottomState(nearBottom: true, hasOverflowBelow: false)
                    }
                    let remaining = geo.contentSize.height - geo.visibleRect.maxY
                    return TranscriptScrollBottomState(
                        nearBottom: remaining <= 64,
                        hasOverflowBelow: remaining > 8
                    )
                } action: { oldState, newState in
                    if oldState.nearBottom != newState.nearBottom {
                        onNearBottomChanged(newState.nearBottom)
                    }
                    if oldState.hasOverflowBelow != newState.hasOverflowBelow {
                        onOverflowBelowChanged?(newState.hasOverflowBelow)
                    }
                }
        } else {
            content
                .simultaneousGesture(
                    DragGesture(minimumDistance: 6)
                        .onChanged { value in
                            onDraggingChanged(true)
                            if value.translation.height > 10 {
                                onUserScrolledUp()
                            }
                        }
                        .onEnded { _ in
                            onDraggingChanged(false)
                        }
                )
        }
    }
}

/// Native UIKit text view providing full range selection handles and system
/// copy/lookup menus, which SwiftUI's `.textSelection(.enabled)` does not offer
/// for partial text inside bubbles or MarkdownUI blocks.
struct SelectableTextView: UIViewRepresentable {
    let text: String

    func makeUIView(context: Context) -> UITextView {
        let view = UITextView()
        view.isEditable = false
        view.isSelectable = true
        view.isScrollEnabled = true
        view.backgroundColor = .clear
        view.font = UIFont.preferredFont(forTextStyle: .body)
        view.adjustsFontForContentSizeCategory = true
        view.dataDetectorTypes = [.link]
        view.textContainerInset = UIEdgeInsets(top: 16, left: 16, bottom: 24, right: 16)
        view.text = text
        return view
    }

    func updateUIView(_ uiView: UITextView, context: Context) {
        if uiView.text != text {
            uiView.text = text
        }
    }
}

private extension NSAttributedString.Key {
    static let miaoBlockquoteBar = NSAttributedString.Key("dev.miao.blockquoteBar")
}

/// Pure TextKit 2 `UITextView` subclass for native chat reading & selection.
/// - Uses Apple's default TextKit 2 (`NSTextLayoutManager`) so selection
///   highlights and blue drag handles hug exact glyph line heights cleanly.
/// - Draws crisp vertical blockquote accent bars (`|`) via a lightweight
///   `CAShapeLayer` measured through TextKit 2 (`textLayoutManager`), matching
///   `Theme.gitHub` without downgrading to TextKit 1.
/// - Attaches a passive outside-tap dismissal recognizer to the enclosing
///   `UIScrollView` ONLY while text is actively selected (`selectedRange.length > 0`).
final class NativeSelectableTextView: UITextView, UIGestureRecognizerDelegate {
    var onDismissOutside: (() -> Void)?
    var hasAppliedInitialSelection = false
    let mountedAt = Date()
    private weak var observedScrollView: UIScrollView?
    private var outsideTapRecognizer: UITapGestureRecognizer?
    private let blockquoteBarLayer = CAShapeLayer()
    private var lastBarLayoutWidth: CGFloat = 0
    private var lastMeasuredWidth: CGFloat = 0
    private var cachedExactWidth: CGFloat = 0
    private var cachedExactSize: CGSize = .zero

    override init(frame: CGRect, textContainer: NSTextContainer?) {
        super.init(frame: frame, textContainer: textContainer)
        configureBarLayer()
    }

    convenience init() {
        // Default initializer keeps pure TextKit 2 on iOS 16+.
        self.init(frame: .zero, textContainer: nil)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    private func configureBarLayer() {
        clipsToBounds = true
        textContainer.lineBreakMode = .byWordWrapping
        blockquoteBarLayer.fillColor = UIColor.tertiaryLabel.cgColor
        blockquoteBarLayer.strokeColor = nil
        layer.addSublayer(blockquoteBarLayer)
        registerForTraitChanges([UITraitUserInterfaceStyle.self]) { (self: NativeSelectableTextView, _) in
            self.blockquoteBarLayer.fillColor = UIColor.tertiaryLabel.cgColor
        }
    }

    func invalidateMeasuredLayout() {
        cachedExactWidth = 0
        cachedExactSize = .zero
        lastBarLayoutWidth = 0
        lastMeasuredWidth = 0
        setNeedsLayout()
        invalidateIntrinsicContentSize()
    }

    override var text: String! {
        didSet {
            invalidateMeasuredLayout()
        }
    }

    override var attributedText: NSAttributedString! {
        didSet {
            invalidateMeasuredLayout()
        }
    }

    override var intrinsicContentSize: CGSize {
        let width = bounds.width > 0 ? bounds.width : lastMeasuredWidth
        guard width > 0 else { return super.intrinsicContentSize }
        return CGSize(width: UIView.noIntrinsicMetric, height: exactSize(forMaxWidth: width).height)
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        if bounds.width > 0 {
            let needsWidthSync = abs(textContainer.size.width - bounds.width) > 0.5
                || abs(bounds.width - lastMeasuredWidth) > 0.5
            if needsWidthSync {
                lastMeasuredWidth = bounds.width
                textContainer.widthTracksTextView = true
                textContainer.size = CGSize(width: bounds.width, height: .greatestFiniteMagnitude)
                if let tlm = textLayoutManager {
                    tlm.ensureLayout(for: tlm.documentRange)
                }
            }
            if bounds.height > 0 {
                let neededHeight = exactSize(forMaxWidth: bounds.width).height
                let shouldScroll = neededHeight > bounds.height + 6
                if isScrollEnabled != shouldScroll {
                    isScrollEnabled = shouldScroll
                }
            }
            if abs(bounds.width - lastBarLayoutWidth) > 0.5 || blockquoteBarLayer.path == nil {
                lastBarLayoutWidth = bounds.width
                if let tlm = textLayoutManager {
                    tlm.ensureLayout(for: tlm.documentRange)
                }
                updateBlockquoteBarPath()
            }
        }
    }

    /// Deterministically computes the exact rendered size at `maxWidth` using
    /// forced non-lazy TextKit 2 layout + `NSAttributedString.boundingRect` lower
    /// bound so SwiftUI `List` cells NEVER clip bottom lines or overlap neighbors
    /// during initial render or cell recycling.
    func exactSize(forMaxWidth maxWidth: CGFloat) -> CGSize {
        let width = max(1, floor(maxWidth))
        if cachedExactWidth > 0, abs(cachedExactWidth - width) < 0.5, cachedExactSize.height > 0 {
            return cachedExactSize
        }

        textContainer.widthTracksTextView = false
        textContainer.size = CGSize(width: width, height: .greatestFiniteMagnitude)

        var measuredWidth: CGFloat = 0
        var measuredHeight: CGFloat = 0

        if let tlm = textLayoutManager {
            tlm.ensureLayout(for: tlm.documentRange)
            tlm.enumerateTextLayoutFragments(
                from: tlm.documentRange.location,
                options: [.ensuresLayout]
            ) { fragment in
                let frame = fragment.layoutFragmentFrame
                if !frame.isNull && !frame.isEmpty {
                    measuredHeight = max(measuredHeight, frame.maxY)
                    for line in fragment.textLineFragments {
                        measuredWidth = max(measuredWidth, ceil(line.typographicBounds.width))
                    }
                }
                return true
            }
            let usage = tlm.usageBoundsForTextContainer
            if !usage.isNull && !usage.isEmpty {
                measuredHeight = max(measuredHeight, usage.maxY)
                measuredWidth = max(measuredWidth, usage.width)
            }
        }

        if let attr = attributedText, attr.length > 0 {
            let bounding = attr.boundingRect(
                with: CGSize(width: width, height: .greatestFiniteMagnitude),
                options: [.usesLineFragmentOrigin, .usesFontLeading],
                context: nil
            )
            if bounding.height.isFinite {
                measuredHeight = max(measuredHeight, ceil(bounding.height))
            }
            if bounding.width.isFinite {
                measuredWidth = max(measuredWidth, ceil(bounding.width))
            }
        }

        let fitted = sizeThatFits(CGSize(width: width, height: .greatestFiniteMagnitude))
        if fitted.height.isFinite {
            measuredHeight = max(measuredHeight, ceil(fitted.height))
        }
        if measuredWidth <= 0, fitted.width.isFinite {
            measuredWidth = ceil(fitted.width)
        }

        let restoredWidth = bounds.width > 0 ? bounds.width : width
        textContainer.size = CGSize(width: restoredWidth, height: .greatestFiniteMagnitude)
        textContainer.widthTracksTextView = true

        let finalWidth = min(width, max(1, ceil(measuredWidth) + 2))
        let finalHeight = max(20, ceil(measuredHeight) + textContainerInset.top + textContainerInset.bottom + 4)
        let result = CGSize(width: finalWidth, height: finalHeight)
        cachedExactWidth = width
        cachedExactSize = result
        return result
    }

    func updateBlockquoteBarPath() {
        guard bounds.width > 0,
              let attributed = attributedText,
              attributed.length > 0,
              let tlm = textLayoutManager,
              let contentStorage = tlm.textContentManager as? NSTextContentStorage
        else {
            blockquoteBarLayer.path = nil
            return
        }

        let fullRange = NSRange(location: 0, length: attributed.length)
        var quoteRanges: [NSRange] = []
        attributed.enumerateAttribute(.miaoBlockquoteBar, in: fullRange, options: []) { value, range, _ in
            if (value as? Bool) == true, range.length > 0 {
                quoteRanges.append(range)
            }
        }
        guard !quoteRanges.isEmpty else {
            blockquoteBarLayer.path = nil
            return
        }

        tlm.ensureLayout(for: tlm.documentRange)
        let path = UIBezierPath()
        let docStart = contentStorage.documentRange.location
        let insetTop = textContainerInset.top

        for nsRange in quoteRanges {
            guard let startLoc = contentStorage.location(docStart, offsetBy: nsRange.location),
                  let endLoc = contentStorage.location(startLoc, offsetBy: nsRange.length),
                  let textRange = NSTextRange(location: startLoc, end: endLoc)
            else { continue }

            var minY = CGFloat.greatestFiniteMagnitude
            var maxY: CGFloat = 0
            tlm.enumerateTextSegments(in: textRange, type: .standard, options: .rangeNotRequired) { _, segmentFrame, _, _ in
                if !segmentFrame.isNull && !segmentFrame.isEmpty {
                    minY = min(minY, segmentFrame.minY)
                    maxY = max(maxY, segmentFrame.maxY)
                }
                return true
            }
            if minY < maxY {
                let barRect = CGRect(
                    x: 1,
                    y: insetTop + minY + 1,
                    width: 3,
                    height: max(14, maxY - minY - 2)
                )
                path.append(UIBezierPath(roundedRect: barRect, cornerRadius: 1.5))
            }
        }
        blockquoteBarLayer.fillColor = UIColor.tertiaryLabel.cgColor
        blockquoteBarLayer.path = path.isEmpty ? nil : path.cgPath
    }

    func updateOutsideTapAttachment(active: Bool) {
        if active {
            attachOutsideTapIfNeeded()
        } else {
            detachOutsideTap()
        }
    }

    /// Used only by fallback `InlineSelectableTextView` (for complex table/code/math
    /// chunks) to select the exact word at `tapPoint` immediately on mount.
    func applyInitialWordSelection(at tapPoint: CGPoint?) {
        let nsText = (attributedText?.string ?? text ?? "") as NSString
        guard nsText.length > 0 else {
            hasAppliedInitialSelection = true
            return
        }
        layoutIfNeeded()
        if let tlm = textLayoutManager {
            tlm.ensureLayout(for: tlm.documentRange)
        }
        becomeFirstResponder()

        let chosenRange = resolveWordRange(at: tapPoint, in: nsText)
        selectedRange = chosenRange
        hasAppliedInitialSelection = true
        updateOutsideTapAttachment(active: chosenRange.length > 0)
        presentNativeEditMenu(for: chosenRange)
    }

    private func resolveWordRange(at tapPoint: CGPoint?, in nsText: NSString) -> NSRange {
        guard nsText.length > 0 else { return NSRange(location: 0, length: 0) }
        var charIndex = 0
        if let tapPoint, bounds.width > 0, bounds.height > 0 {
            let clamped = CGPoint(
                x: min(max(0, tapPoint.x), max(0, bounds.width - 1)),
                y: min(max(0, tapPoint.y), max(0, bounds.height - 1))
            )
            if let pos = closestPosition(to: clamped) {
                charIndex = offset(from: beginningOfDocument, to: pos)
            }
        }
        charIndex = min(max(0, charIndex), max(0, nsText.length - 1))

        if let pos = position(from: beginningOfDocument, offset: charIndex) {
            let candidates: [UITextRange?] = [
                tokenizer.rangeEnclosingPosition(pos, with: .word, inDirection: .layout(.left)),
                tokenizer.rangeEnclosingPosition(pos, with: .word, inDirection: .layout(.right)),
                position(from: pos, offset: -1).flatMap {
                    tokenizer.rangeEnclosingPosition($0, with: .word, inDirection: .layout(.left))
                },
                position(from: pos, offset: 1).flatMap {
                    tokenizer.rangeEnclosingPosition($0, with: .word, inDirection: .layout(.right))
                },
            ]
            for range in candidates {
                if let range, !range.isEmpty {
                    let loc = offset(from: beginningOfDocument, to: range.start)
                    let len = offset(from: range.start, to: range.end)
                    if loc >= 0, len > 0, loc + len <= nsText.length {
                        let sub = nsText.substring(with: NSRange(location: loc, length: len))
                        if !sub.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                            return NSRange(location: loc, length: len)
                        }
                    }
                }
            }
        }

        var nearestWord: NSRange?
        var nearestDistance = Int.max
        nsText.enumerateSubstrings(
            in: NSRange(location: 0, length: nsText.length),
            options: [.byWords, .substringNotRequired]
        ) { _, subRange, _, stop in
            if NSLocationInRange(charIndex, subRange) {
                nearestWord = subRange
                stop.pointee = true
                return
            }
            let dist = charIndex < subRange.location
                ? (subRange.location - charIndex)
                : (charIndex - NSMaxRange(subRange))
            if dist < nearestDistance {
                nearestDistance = dist
                nearestWord = subRange
            }
        }
        if let nearestWord, nearestWord.length > 0 {
            return nearestWord
        }
        return nsText.rangeOfComposedCharacterSequence(at: charIndex)
    }

    private func presentNativeEditMenu(for range: NSRange) {
        guard range.length > 0,
              let start = position(from: beginningOfDocument, offset: range.location),
              let end = position(from: start, offset: range.length),
              let textRange = textRange(from: start, to: end)
        else { return }

        let selectionRect = convert(firstRect(for: textRange), from: textInputView)
        let anchorPoint = CGPoint(
            x: selectionRect.midX.isFinite ? selectionRect.midX : bounds.midX,
            y: selectionRect.minY.isFinite ? selectionRect.minY : bounds.minY
        )

        let builtInMenu = (interactions + textInputView.interactions)
            .compactMap { $0 as? UIEditMenuInteraction }
            .first
        if let builtInMenu {
            let config = UIEditMenuConfiguration(identifier: nil, sourcePoint: anchorPoint)
            builtInMenu.presentEditMenu(with: config)
        } else {
            let midpoint = min(range.location + max(0, range.length / 2), (text as NSString?)?.length ?? range.location)
            selectedRange = NSRange(location: midpoint, length: 0)
            select(nil)
            if selectedRange.length == 0 {
                selectedRange = range
            }
        }
    }

    override func didMoveToSuperview() {
        super.didMoveToSuperview()
        if superview == nil {
            detachOutsideTap()
        }
    }

    override func didMoveToWindow() {
        super.didMoveToWindow()
        if window == nil {
            detachOutsideTap()
        } else {
            setNeedsLayout()
        }
    }

    private func attachOutsideTapIfNeeded() {
        var ancestor = superview
        var targetScrollView: UIScrollView?
        while let current = ancestor {
            if let sv = current as? UIScrollView, sv !== self {
                targetScrollView = sv
                break
            }
            ancestor = current.superview
        }
        guard let targetScrollView else { return }
        if observedScrollView === targetScrollView, outsideTapRecognizer != nil {
            return
        }
        detachOutsideTap()
        let tap = UITapGestureRecognizer(target: self, action: #selector(handleOutsideTap(_:)))
        tap.cancelsTouchesInView = false
        tap.delaysTouchesBegan = false
        tap.delaysTouchesEnded = false
        tap.delegate = self
        targetScrollView.addGestureRecognizer(tap)
        observedScrollView = targetScrollView
        outsideTapRecognizer = tap
    }

    func detachOutsideTap() {
        if let tap = outsideTapRecognizer, let sv = observedScrollView {
            sv.removeGestureRecognizer(tap)
        }
        outsideTapRecognizer = nil
        observedScrollView = nil
    }

    @objc private func handleOutsideTap(_ recognizer: UITapGestureRecognizer) {
        guard recognizer.state == .ended else { return }
        let point = recognizer.location(in: self)
        if !bounds.insetBy(dx: -20, dy: -20).contains(point) {
            selectedRange = NSRange(location: 0, length: 0)
            resignFirstResponder()
            detachOutsideTap()
            onDismissOutside?()
        }
    }

    func gestureRecognizer(
        _ gestureRecognizer: UIGestureRecognizer,
        shouldRecognizeSimultaneouslyWith otherGestureRecognizer: UIGestureRecognizer
    ) -> Bool {
        true
    }
}

/// Renders Markdown into a styled `NSAttributedString` matching `MarkdownChunkView`'s
/// visual hierarchy (headings, bold/italic, inline code, lists, blockquotes with
/// drawn left accent bars, and fenced code blocks).
///
/// IMPORTANT: Uses `paragraphSpacing = 0` on every text line and inserts a compact
/// blank spacer line (`fontSize: 9`) between blocks instead of `paragraphSpacing`,
/// so UIKit's blue selection handles ALWAYS hug the exact 1-line glyph height and
/// NEVER stretch downward into the next line.
@MainActor
enum InlineMarkdownAttributedBuilder {
    static func build(
        from rawMarkdown: String,
        baseFontSize: CGFloat = 16,
        textColor: UIColor = .label
    ) -> NSAttributedString {
        let sanitized = LocalMarkdown.sanitizeSingleTildes(rawMarkdown)
        let lines = sanitized.split(separator: "\n", omittingEmptySubsequences: false).map(String.init)
        let result = NSMutableAttributedString()

        var activeFenceChar: Character?
        var activeFenceCount = 0
        var codeBuffer: [String] = []
        var paragraphBuffer: [String] = []
        var quoteBuffer: [String] = []

        func appendSpacerIfNeeded(heightFontSize: CGFloat = 11) {
            guard result.length > 0 else { return }
            let spacerStyle = NSMutableParagraphStyle()
            spacerStyle.lineSpacing = 0
            spacerStyle.paragraphSpacing = 0
            let spacerAttrs: [NSAttributedString.Key: Any] = [
                .font: UIFont.systemFont(ofSize: heightFontSize),
                .paragraphStyle: spacerStyle,
            ]
            result.append(NSAttributedString(string: "\n", attributes: spacerAttrs))
            result.append(NSAttributedString(string: "\n", attributes: spacerAttrs))
        }

        func appendTightBreakIfNeeded() {
            guard result.length > 0 else { return }
            result.append(NSAttributedString(string: "\n"))
        }

        func flushParagraph() {
            guard !paragraphBuffer.isEmpty else { return }
            let joined = paragraphBuffer.joined(separator: "\n")
            paragraphBuffer.removeAll(keepingCapacity: true)
            appendSpacerIfNeeded(heightFontSize: 11)
            let style = NSMutableParagraphStyle()
            style.lineSpacing = 2.0
            style.paragraphSpacing = 0
            result.append(inlineAttributed(joined, fontSize: baseFontSize, weight: .regular, color: textColor, paragraphStyle: style))
        }

        func flushQuote() {
            guard !quoteBuffer.isEmpty else { return }
            let joined = quoteBuffer.joined(separator: "\n")
            quoteBuffer.removeAll(keepingCapacity: true)
            appendSpacerIfNeeded(heightFontSize: 11)
            let style = NSMutableParagraphStyle()
            style.lineSpacing = 2.0
            style.paragraphSpacing = 0
            style.firstLineHeadIndent = 14
            style.headIndent = 14
            let attr = NSMutableAttributedString(
                attributedString: inlineAttributed(joined, fontSize: baseFontSize, weight: .regular, color: UIColor.secondaryLabel, paragraphStyle: style)
            )
            attr.addAttribute(.miaoBlockquoteBar, value: true, range: NSRange(location: 0, length: attr.length))
            result.append(attr)
        }

        func flushCodeBlock() {
            guard !codeBuffer.isEmpty else { return }
            let joined = codeBuffer.joined(separator: "\n")
            codeBuffer.removeAll(keepingCapacity: true)
            appendSpacerIfNeeded(heightFontSize: 9)
            let style = NSMutableParagraphStyle()
            style.lineSpacing = 2
            style.paragraphSpacing = 0
            style.firstLineHeadIndent = 8
            style.headIndent = 8
            let attrs: [NSAttributedString.Key: Any] = [
                .font: UIFont.monospacedSystemFont(ofSize: max(12, baseFontSize - 1.5), weight: .regular),
                .foregroundColor: textColor,
                .backgroundColor: UIColor.secondarySystemFill.withAlphaComponent(0.45),
                .paragraphStyle: style,
            ]
            result.append(NSAttributedString(string: joined, attributes: attrs))
        }

        var prevWasListItem = false

        for line in lines {
            let strippedIndent = line.drop(while: { $0 == " " })
            let indentCount = line.count - strippedIndent.count

            if indentCount <= 3, let first = strippedIndent.first, first == "`" || first == "~" {
                let runCount = strippedIndent.prefix(while: { $0 == first }).count
                if runCount >= 3 {
                    if let current = activeFenceChar {
                        let rest = strippedIndent.dropFirst(runCount).trimmingCharacters(in: .whitespacesAndNewlines)
                        if first == current && runCount >= activeFenceCount && rest.isEmpty {
                            flushCodeBlock()
                            activeFenceChar = nil
                            activeFenceCount = 0
                            prevWasListItem = false
                            continue
                        }
                    } else {
                        let info = strippedIndent.dropFirst(runCount)
                        if first == "~" || !info.contains("`") {
                            flushParagraph()
                            flushQuote()
                            activeFenceChar = first
                            activeFenceCount = runCount
                            prevWasListItem = false
                            continue
                        }
                    }
                }
            }

            if activeFenceChar != nil {
                codeBuffer.append(line)
                continue
            }

            let trimmed = line.trimmingCharacters(in: .whitespaces)
            if trimmed.isEmpty {
                flushParagraph()
                flushQuote()
                prevWasListItem = false
                continue
            }

            // Horizontal rule (`---`, `***`, `___`)
            if trimmed.count >= 3,
               let ch = trimmed.first,
               (ch == "-" || ch == "*" || ch == "_"),
               trimmed.allSatisfy({ $0 == ch || $0 == " " }) {
                flushParagraph()
                flushQuote()
                prevWasListItem = false
                continue
            }

            // Blockquote (`> `)
            if trimmed.hasPrefix(">") {
                flushParagraph()
                prevWasListItem = false
                var content = String(trimmed.dropFirst())
                if content.hasPrefix(" ") { content.removeFirst() }
                if content.trimmingCharacters(in: .whitespaces).isEmpty {
                    // Blank `>` separator line splits adjacent quote paragraphs cleanly.
                    flushQuote()
                } else {
                    quoteBuffer.append(content)
                }
                continue
            } else {
                flushQuote()
            }

            // ATX Heading (`# `..`###### `)
            if let heading = parseHeading(trimmed) {
                flushParagraph()
                prevWasListItem = false
                let headingSize: CGFloat
                switch heading.level {
                case 1: headingSize = baseFontSize + 7
                case 2: headingSize = baseFontSize + 4
                case 3: headingSize = baseFontSize + 2
                case 4: headingSize = baseFontSize + 1
                default: headingSize = baseFontSize
                }
                appendSpacerIfNeeded(heightFontSize: 10)
                let style = NSMutableParagraphStyle()
                style.lineSpacing = 2.5
                style.paragraphSpacing = 0
                result.append(inlineAttributed(heading.text, fontSize: headingSize, weight: .semibold, color: textColor, paragraphStyle: style))
                continue
            }

            // Unordered list (`- `, `* `, `+ `)
            if trimmed.count >= 2,
               let first = trimmed.first,
               (first == "-" || first == "*" || first == "+"),
               trimmed.dropFirst().first == " " {
                flushParagraph()
                if prevWasListItem {
                    appendTightBreakIfNeeded()
                } else {
                    appendSpacerIfNeeded(heightFontSize: 8)
                }
                prevWasListItem = true
                let itemText = "• " + String(trimmed.dropFirst(2))
                let style = NSMutableParagraphStyle()
                style.lineSpacing = 2.5
                style.paragraphSpacing = 0
                style.firstLineHeadIndent = 4
                style.headIndent = 16
                result.append(inlineAttributed(itemText, fontSize: baseFontSize, weight: .regular, color: textColor, paragraphStyle: style))
                continue
            }

            // Ordered list (`1. `)
            if let dotIdx = trimmed.firstIndex(of: "."),
               dotIdx > trimmed.startIndex,
               trimmed[..<dotIdx].allSatisfy(\.isNumber),
               trimmed.index(after: dotIdx) < trimmed.endIndex,
               trimmed[trimmed.index(after: dotIdx)] == " " {
                flushParagraph()
                if prevWasListItem {
                    appendTightBreakIfNeeded()
                } else {
                    appendSpacerIfNeeded(heightFontSize: 8)
                }
                prevWasListItem = true
                let style = NSMutableParagraphStyle()
                style.lineSpacing = 2.5
                style.paragraphSpacing = 0
                style.firstLineHeadIndent = 4
                style.headIndent = 20
                result.append(inlineAttributed(trimmed, fontSize: baseFontSize, weight: .regular, color: textColor, paragraphStyle: style))
                continue
            }

            prevWasListItem = false
            paragraphBuffer.append(line)
        }

        flushParagraph()
        flushQuote()
        flushCodeBlock()
        return result
    }

    private static func parseHeading(_ trimmed: String) -> (level: Int, text: String)? {
        let hashes = trimmed.prefix(while: { $0 == "#" })
        guard (1...6).contains(hashes.count) else { return nil }
        let rest = trimmed.dropFirst(hashes.count)
        guard rest.first == " " else { return nil }
        let text = rest.trimmingCharacters(in: .whitespaces)
        guard !text.isEmpty else { return nil }
        return (hashes.count, text)
    }

    private static func inlineAttributed(
        _ raw: String,
        fontSize: CGFloat,
        weight: UIFont.Weight,
        color: UIColor,
        paragraphStyle: NSParagraphStyle
    ) -> NSAttributedString {
        let baseFont = UIFont.systemFont(ofSize: fontSize, weight: weight)
        let options = AttributedString.MarkdownParsingOptions(
            allowsExtendedAttributes: false,
            interpretedSyntax: .inlineOnlyPreservingWhitespace,
            failurePolicy: .returnPartiallyParsedIfPossible
        )
        guard let parsed = try? AttributedString(markdown: raw, options: options) else {
            return NSAttributedString(string: raw, attributes: [
                .font: baseFont,
                .foregroundColor: color,
                .paragraphStyle: paragraphStyle,
            ])
        }

        let mutable = NSMutableAttributedString(parsed)
        let fullRange = NSRange(location: 0, length: mutable.length)
        mutable.addAttribute(.paragraphStyle, value: paragraphStyle, range: fullRange)
        mutable.addAttribute(.foregroundColor, value: color, range: fullRange)

        mutable.enumerateAttributes(in: fullRange, options: []) { attrs, range, _ in
            if let existingFont = attrs[.font] as? UIFont {
                let traits = existingFont.fontDescriptor.symbolicTraits
                let resolvedFont: UIFont
                if traits.contains(.traitMonoSpace) {
                    resolvedFont = UIFont.monospacedSystemFont(ofSize: max(12, fontSize - 1), weight: weight)
                    mutable.addAttribute(.backgroundColor, value: UIColor.secondarySystemFill.withAlphaComponent(0.5), range: range)
                } else {
                    var targetTraits: UIFontDescriptor.SymbolicTraits = []
                    if traits.contains(.traitBold) || weight == .semibold || weight == .bold {
                        targetTraits.insert(.traitBold)
                    }
                    if traits.contains(.traitItalic) {
                        targetTraits.insert(.traitItalic)
                    }
                    if !targetTraits.isEmpty,
                       let desc = baseFont.fontDescriptor.withSymbolicTraits(targetTraits) {
                        resolvedFont = UIFont(descriptor: desc, size: fontSize)
                    } else {
                        resolvedFont = baseFont
                    }
                }
                mutable.addAttribute(.font, value: resolvedFont, range: range)
            } else {
                mutable.addAttribute(.font, value: baseFont, range: range)
            }
            if attrs[.link] != nil {
                mutable.addAttribute(.foregroundColor, value: UIColor.systemBlue, range: range)
            }
        }
        return mutable
    }
}

/// Always-on native TextKit 2 text view used directly inside chat bubbles.
/// Because the reading view IS the selectable `UITextView`, double-tapping any
/// word invokes iOS's native word selection, blue drag handles, loupe, and
/// `询问 Miao | 拷贝 | 全选 | 查询` menu in-place with ZERO view swap, ZERO
/// format change, and ZERO scroll jump.
struct InlineSelectableTextView: UIViewRepresentable {
    let text: String
    var font: UIFont = .systemFont(ofSize: 16)
    var scalesWithDynamicType: Bool = false
    var textColor: UIColor = .label
    var tintColor: UIColor = .systemBlue
    var renderMarkdown: Bool = false
    /// When `true`, mounts passively as the normal chat text view (zero auto-select).
    /// When `false` (fallback for complex MarkdownUI chunks), auto-selects the tapped word.
    var passiveAlwaysSelectable: Bool = false
    var initialTapPoint: CGPoint? = nil
    var onOpenFileURL: ((URL) -> Void)? = nil
    var onAskAboutSelection: ((String) -> Void)? = nil
    var onDismissOutside: (() -> Void)? = nil

    @Environment(\.colorScheme) private var colorScheme

    func makeCoordinator() -> Coordinator {
        Coordinator(
            passiveAlwaysSelectable: passiveAlwaysSelectable,
            onOpenFileURL: onOpenFileURL,
            onAskAboutSelection: onAskAboutSelection,
            onDismissOutside: onDismissOutside
        )
    }

    func makeUIView(context: Context) -> NativeSelectableTextView {
        let view = NativeSelectableTextView()
        view.isEditable = false
        view.isSelectable = true
        view.isScrollEnabled = false
        view.backgroundColor = .clear
        view.font = font
        view.adjustsFontForContentSizeCategory = scalesWithDynamicType
        view.textColor = textColor
        view.tintColor = tintColor
        view.dataDetectorTypes = [.link]
        view.textContainerInset = .zero
        view.textContainer.lineFragmentPadding = 0
        view.setContentHuggingPriority(.required, for: .horizontal)
        view.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        view.setContentCompressionResistancePriority(.required, for: .vertical)
        view.setContentHuggingPriority(.required, for: .vertical)
        view.delegate = context.coordinator
        view.onDismissOutside = onDismissOutside
        context.coordinator.lastRenderedText = text
        context.coordinator.lastRenderMarkdown = renderMarkdown
        context.coordinator.lastFont = font
        context.coordinator.lastTextColor = textColor
        context.coordinator.lastColorScheme = colorScheme
        applyContent(to: view)

        if !passiveAlwaysSelectable {
            let tapPoint = initialTapPoint
            Task { @MainActor in
                await Task.yield()
                if view.bounds.width <= 0 {
                    try? await Task.sleep(for: .milliseconds(30))
                }
                guard view.window != nil else { return }
                view.applyInitialWordSelection(at: tapPoint)
            }
        } else {
            view.hasAppliedInitialSelection = true
        }
        return view
    }

    func updateUIView(_ uiView: NativeSelectableTextView, context: Context) {
        context.coordinator.passiveAlwaysSelectable = passiveAlwaysSelectable
        context.coordinator.onOpenFileURL = onOpenFileURL
        context.coordinator.onAskAboutSelection = onAskAboutSelection
        context.coordinator.onDismissOutside = onDismissOutside
        uiView.onDismissOutside = onDismissOutside
        uiView.tintColor = tintColor
        if context.coordinator.lastRenderedText != text
            || context.coordinator.lastRenderMarkdown != renderMarkdown
            || context.coordinator.lastFont != font
            || context.coordinator.lastTextColor != textColor
            || context.coordinator.lastColorScheme != colorScheme {
            context.coordinator.lastRenderedText = text
            context.coordinator.lastRenderMarkdown = renderMarkdown
            context.coordinator.lastFont = font
            context.coordinator.lastTextColor = textColor
            context.coordinator.lastColorScheme = colorScheme
            applyContent(to: uiView)
            uiView.invalidateIntrinsicContentSize()
        }
    }

    private func applyContent(to view: NativeSelectableTextView) {
        if renderMarkdown {
            view.attributedText = InlineMarkdownAttributedBuilder.build(
                from: text,
                baseFontSize: font.pointSize,
                textColor: textColor
            )
        } else {
            view.font = font
            view.adjustsFontForContentSizeCategory = scalesWithDynamicType
            view.textColor = textColor
            view.text = text
        }
    }

    func sizeThatFits(_ proposal: ProposedViewSize, uiView: NativeSelectableTextView, context: Context) -> CGSize {
        if let w = proposal.width, w.isFinite, w > 0,
           let h = proposal.height, h.isFinite, h > 0 {
            return CGSize(width: w, height: h)
        }
        let maxWidth: CGFloat
        if let w = proposal.width, w.isFinite, w > 0 {
            maxWidth = w
        } else if proposal.width == nil {
            let screenCap = (uiView.window?.windowScene?.screen.bounds.width ?? 393) - 96
            maxWidth = max(240, screenCap)
        } else if uiView.bounds.width > 0 {
            maxWidth = uiView.bounds.width
        } else {
            maxWidth = 300
        }
        return uiView.exactSize(forMaxWidth: maxWidth)
    }

    static func dismantleUIView(_ uiView: NativeSelectableTextView, coordinator: Coordinator) {
        uiView.delegate = nil
        uiView.detachOutsideTap()
    }

    @MainActor
    final class Coordinator: NSObject, UITextViewDelegate {
        var passiveAlwaysSelectable: Bool
        var onOpenFileURL: ((URL) -> Void)?
        var onAskAboutSelection: ((String) -> Void)?
        var onDismissOutside: (() -> Void)?
        var lastRenderedText: String?
        var lastRenderMarkdown: Bool?
        var lastFont: UIFont?
        var lastTextColor: UIColor?
        var lastColorScheme: ColorScheme?

        init(
            passiveAlwaysSelectable: Bool,
            onOpenFileURL: ((URL) -> Void)?,
            onAskAboutSelection: ((String) -> Void)?,
            onDismissOutside: (() -> Void)?
        ) {
            self.passiveAlwaysSelectable = passiveAlwaysSelectable
            self.onOpenFileURL = onOpenFileURL
            self.onAskAboutSelection = onAskAboutSelection
            self.onDismissOutside = onDismissOutside
        }

        func textViewDidChangeSelection(_ textView: UITextView) {
            guard let selectable = textView as? NativeSelectableTextView else { return }
            let hasSelection = textView.selectedRange.length > 0
            selectable.updateOutsideTapAttachment(active: hasSelection)
            guard !passiveAlwaysSelectable,
                  selectable.hasAppliedInitialSelection,
                  Date().timeIntervalSince(selectable.mountedAt) > 0.30
            else { return }
            if !hasSelection {
                textView.resignFirstResponder()
                onDismissOutside?()
            }
        }

        func textView(
            _ textView: UITextView,
            primaryActionFor textItem: UITextItem,
            defaultAction: UIAction
        ) -> UIAction? {
            if case .link(let url) = textItem.content,
               url.scheme?.lowercased() == "file",
               let onOpenFileURL {
                return UIAction { _ in
                    onOpenFileURL(url)
                }
            }
            return defaultAction
        }

        func textView(
            _ textView: UITextView,
            editMenuForTextIn range: NSRange,
            suggestedActions: [UIMenuElement]
        ) -> UIMenu? {
            guard range.length > 0, let onAskAboutSelection else {
                return UIMenu(children: suggestedActions)
            }
            let nsString = (textView.attributedText?.string ?? textView.text ?? "") as NSString
            guard range.location >= 0, NSMaxRange(range) <= nsString.length else {
                return UIMenu(children: suggestedActions)
            }
            let selected = nsString.substring(with: range).trimmingCharacters(in: .whitespacesAndNewlines)
            guard !selected.isEmpty else {
                return UIMenu(children: suggestedActions)
            }
            let askAction = UIAction(title: "询问 Miao", image: UIImage(systemName: "sparkles")) { [weak self, weak textView] _ in
                textView?.selectedRange = NSRange(location: 0, length: 0)
                textView?.resignFirstResponder()
                (textView as? NativeSelectableTextView)?.detachOutsideTap()
                self?.onDismissOutside?()
                self?.onAskAboutSelection?(selected)
            }
            var items = suggestedActions
            items.insert(askAction, at: 0)
            return UIMenu(children: items)
        }
    }
}

struct SelectableTextSheet: View {
    let text: String
    @Environment(\.dismiss) private var dismiss
    @State private var copied = false

    var body: some View {
        NavigationStack {
            SelectableTextView(text: text)
                .navigationTitle("选择文本")
                .navigationBarTitleDisplayMode(.inline)
                .toolbar {
                    ToolbarItem(placement: .topBarLeading) {
                        Button(copied ? "已复制" : "复制全部") {
                            UIPasteboard.general.string = text
                            copied = true
                            Task {
                                try? await Task.sleep(for: .seconds(1.5))
                                copied = false
                            }
                        }
                    }
                    ToolbarItem(placement: .topBarTrailing) {
                        Button("完成") { dismiss() }
                    }
                }
        }
    }
}

// MARK: - Unified Interactive Question Popup

struct QuestionPromptOption: Identifiable, Equatable, Sendable {
    let id: String
    let label: String
    let description: String?

    init(label: String, description: String? = nil) {
        self.id = label
        self.label = label
        self.description = description
    }
}

struct QuestionPromptItem: Identifiable, Equatable, Sendable {
    let id: String
    let question: String
    let header: String?
    let options: [QuestionPromptOption]
    let multiSelect: Bool
    let custom: Bool
}

struct QuestionPromptRequest: Identifiable, Equatable, Sendable {
    let id: String
    let questions: [QuestionPromptItem]
}

/// Unified bottom popup sheet matching the card-based `配置` / `本机配置` style,
/// shared by both remote computer sessions (agy / miao) and local on-device miao.
@MainActor
struct QuestionPromptSheet: View {
    let request: QuestionPromptRequest
    let sourceLabel: String
    let sourceIcon: String
    var busy: Bool = false
    var submitted: Bool = false
    var error: String? = nil
    var canReply: Bool = true
    let onSubmit: ([[String]]) -> Void
    let onSkip: () -> Void

    @State private var selected: [Int: Set<String>] = [:]
    @State private var customSelected: [Int: Bool] = [:]
    @State private var customAnswers: [Int: String] = [:]
    @FocusState private var focusedCustomIndex: Int?

    private var sheetBackground: Color { Color(uiColor: .systemGroupedBackground) }
    private var cardBackground: Color { Color(uiColor: .secondarySystemGroupedBackground) }

    private func trimmedCustom(at index: Int) -> String {
        (customAnswers[index] ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
    }

    private func isCustomChecked(at index: Int) -> Bool {
        customSelected[index] == true
    }

    private func selectedCount(at index: Int, item: QuestionPromptItem) -> Int {
        let pickedCount = item.options.filter { selected[index]?.contains($0.label) == true }.count
        let customCount = (isCustomChecked(at: index) && !trimmedCustom(at: index).isEmpty) ? 1 : 0
        return pickedCount + customCount
    }

    private var totalSelectedCount: Int {
        request.questions.enumerated().reduce(0) { sum, pair in
            sum + selectedCount(at: pair.offset, item: pair.element)
        }
    }

    private var canSubmit: Bool {
        guard canReply, !busy, !submitted, !request.questions.isEmpty else { return false }
        return request.questions.enumerated().allSatisfy { index, item in
            let picked = selected[index] ?? []
            let customReady = isCustomChecked(at: index) && !trimmedCustom(at: index).isEmpty
            if isCustomChecked(at: index), trimmedCustom(at: index).isEmpty, picked.isEmpty {
                return false
            }
            return !picked.isEmpty || customReady || (!item.custom && !picked.isEmpty)
        }
    }

    var body: some View {
        VStack(spacing: 14) {
            headerView

            if let error, !error.isEmpty {
                Text(error)
                    .font(.footnote)
                    .foregroundStyle(.red)
                    .multilineTextAlignment(.center)
                    .padding(.horizontal, 20)
            }

            ScrollView {
                VStack(spacing: 14) {
                    ForEach(Array(request.questions.enumerated()), id: \.element.id) { index, item in
                        questionCard(index: index, item: item)
                    }
                }
                .padding(.horizontal, 18)
                .padding(.bottom, 8)
            }
            .scrollBounceBehavior(.basedOnSize)
            .scrollDismissesKeyboard(.interactively)

            if canReply {
                footerButtons
                    .padding(.horizontal, 18)
                    .padding(.bottom, 16)
            } else {
                Text("当前设备为只读权限，无法回复此提问。")
                    .font(.footnote)
                    .foregroundStyle(.secondary)
                    .padding(.bottom, 18)
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .background(sheetBackground.ignoresSafeArea())
        .disabled(busy || submitted)
    }

    private var headerView: some View {
        VStack(spacing: 6) {
            Text("需要你确认")
                .font(.headline.weight(.semibold))
            HStack(spacing: 5) {
                Image(systemName: sourceIcon)
                    .font(.caption2.weight(.semibold))
                Text(sourceLabel)
                    .font(.caption.weight(.medium))
            }
            .foregroundStyle(Color.blue)
            .padding(.horizontal, 10)
            .padding(.vertical, 4)
            .background(Color.blue.opacity(0.10), in: Capsule())
        }
        .padding(.top, 18)
    }

    private func questionCard(index: Int, item: QuestionPromptItem) -> some View {
        let count = selectedCount(at: index, item: item)
        return VStack(alignment: .leading, spacing: 0) {
            VStack(alignment: .leading, spacing: 6) {
                HStack(spacing: 6) {
                    if let header = item.header, !header.isEmpty {
                        Text(header)
                            .font(.caption2.weight(.semibold))
                            .foregroundStyle(Color.blue)
                            .padding(.horizontal, 7)
                            .padding(.vertical, 2)
                            .background(Color.blue.opacity(0.12), in: Capsule())
                    }
                    Text("可单选/多选")
                        .font(.caption2.weight(.medium))
                        .foregroundStyle(.secondary)
                        .padding(.horizontal, 7)
                        .padding(.vertical, 2)
                        .background(Color.primary.opacity(0.06), in: Capsule())
                    if count > 0 {
                        Text("已选 \(count) 项")
                            .font(.caption2.weight(.semibold))
                            .foregroundStyle(Color.blue)
                    }
                    Spacer()
                    if request.questions.count > 1 {
                        Text("\(index + 1) / \(request.questions.count)")
                            .font(.caption2.monospacedDigit())
                            .foregroundStyle(.secondary)
                    }
                }
                Text(item.question)
                    .font(.body.weight(.semibold))
                    .foregroundStyle(.primary)
                    .fixedSize(horizontal: false, vertical: true)
            }
            .padding(.horizontal, 16)
            .padding(.vertical, 14)

            if !item.options.isEmpty {
                Divider().opacity(0.45)
                ForEach(Array(item.options.enumerated()), id: \.element.id) { optIndex, option in
                    optionRow(index: index, option: option)
                    if optIndex < item.options.count - 1 || item.custom {
                        Divider().opacity(0.45).padding(.leading, 46)
                    }
                }
            }

            if item.custom {
                if item.options.isEmpty {
                    Divider().opacity(0.45)
                }
                customAnswerRow(index: index)
            }
        }
        .background(cardBackground, in: RoundedRectangle(cornerRadius: 20, style: .continuous))
        .overlay(
            RoundedRectangle(cornerRadius: 20, style: .continuous)
                .strokeBorder(Color.primary.opacity(0.06), lineWidth: 0.75)
        )
    }

    private func optionRow(index: Int, option: QuestionPromptOption) -> some View {
        let isPicked = selected[index]?.contains(option.label) == true
        return Button {
            UIImpactFeedbackGenerator(style: .light).impactOccurred()
            var values = selected[index] ?? []
            if values.contains(option.label) {
                values.remove(option.label)
            } else {
                values.insert(option.label)
            }
            selected[index] = values
        } label: {
            HStack(alignment: .top, spacing: 11) {
                Image(systemName: isPicked ? "checkmark.square.fill" : "square")
                    .font(.system(size: 19))
                    .foregroundStyle(isPicked ? Color.blue : Color.secondary.opacity(0.45))
                    .padding(.top, 1)
                VStack(alignment: .leading, spacing: 2) {
                    Text(option.label)
                        .font(.body)
                        .foregroundStyle(.primary)
                        .fixedSize(horizontal: false, vertical: true)
                    if let description = option.description, !description.isEmpty {
                        Text(description)
                            .font(.caption)
                            .foregroundStyle(.secondary)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                }
                Spacer(minLength: 4)
            }
            .padding(.horizontal, 16)
            .padding(.vertical, 13)
            .background(isPicked ? Color.blue.opacity(0.08) : Color.clear)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
    }

    private func customAnswerRow(index: Int) -> some View {
        let checked = isCustomChecked(at: index)
        return VStack(alignment: .leading, spacing: 10) {
            Button {
                UIImpactFeedbackGenerator(style: .light).impactOccurred()
                let next = !checked
                customSelected[index] = next
                if next {
                    focusedCustomIndex = index
                } else if focusedCustomIndex == index {
                    focusedCustomIndex = nil
                }
            } label: {
                HStack(alignment: .center, spacing: 11) {
                    Image(systemName: checked ? "checkmark.square.fill" : "square")
                        .font(.system(size: 19))
                        .foregroundStyle(checked ? Color.blue : Color.secondary.opacity(0.45))
                    VStack(alignment: .leading, spacing: 2) {
                        Text("其他（自定义回答）")
                            .font(.body)
                            .foregroundStyle(.primary)
                        if !checked {
                            Text("勾选后可输入补充或自定义答案")
                                .font(.caption)
                                .foregroundStyle(.secondary)
                        }
                    }
                    Spacer(minLength: 4)
                }
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)

            if checked {
                TextField(
                    "输入你的自定义回答…",
                    text: Binding(
                        get: { customAnswers[index] ?? "" },
                        set: { value in
                            customAnswers[index] = value
                            if !value.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                                customSelected[index] = true
                            }
                        }
                    ),
                    axis: .vertical
                )
                .focused($focusedCustomIndex, equals: index)
                .lineLimit(1...4)
                .font(.subheadline)
                .padding(.horizontal, 12)
                .padding(.vertical, 10)
                .background(Color.primary.opacity(0.05), in: RoundedRectangle(cornerRadius: 12, style: .continuous))
                .overlay(
                    RoundedRectangle(cornerRadius: 12, style: .continuous)
                        .strokeBorder(Color.blue.opacity(0.35), lineWidth: 1)
                )
                .padding(.leading, 30)
            }
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 13)
        .background(checked ? Color.blue.opacity(0.08) : Color.clear)
    }

    private var footerButtons: some View {
        HStack(spacing: 12) {
            Button {
                focusedCustomIndex = nil
                UIImpactFeedbackGenerator(style: .light).impactOccurred()
                onSkip()
            } label: {
                Text("跳过")
                    .font(.body.weight(.semibold))
                    .foregroundStyle(.primary)
                    .frame(maxWidth: .infinity)
                    .frame(height: 50)
                    .background(Color.primary.opacity(0.08), in: Capsule())
            }
            .buttonStyle(.plain)
            .frame(maxWidth: 108)

            Button {
                focusedCustomIndex = nil
                UIImpactFeedbackGenerator(style: .light).impactOccurred()
                onSubmit(collectedAnswers())
            } label: {
                HStack(spacing: 8) {
                    if submitted {
                        Image(systemName: "checkmark.circle.fill")
                            .font(.body.weight(.semibold))
                        Text("已提交")
                            .font(.body.weight(.semibold))
                    } else if busy {
                        ProgressView()
                            .tint(.white)
                        Text("正在提交…")
                            .font(.body.weight(.semibold))
                    } else {
                        Text(totalSelectedCount > 1 ? "提交回答（\(totalSelectedCount) 项）" : "提交回答")
                            .font(.body.weight(.semibold))
                    }
                }
                .foregroundStyle(.white)
                .frame(maxWidth: .infinity)
                .frame(height: 50)
                .background(submitButtonBackground, in: Capsule())
            }
            .buttonStyle(.plain)
            .disabled(!canSubmit && !submitted)
        }
    }

    private var submitButtonBackground: Color {
        if submitted { return .green }
        if busy || canSubmit { return .blue }
        return Color.blue.opacity(0.35)
    }

    private func collectedAnswers() -> [[String]] {
        request.questions.enumerated().map { index, item in
            let pickedLabels = item.options
                .map(\.label)
                .filter { selected[index]?.contains($0) == true }
            let custom = isCustomChecked(at: index) ? trimmedCustom(at: index) : ""
            if custom.isEmpty {
                return pickedLabels
            }
            return pickedLabels + [custom]
        }
    }
}

// MARK: - Animated miao Cat Mark (faithful port of mtty.dev MiaoMark)

/// Layered animated portrait of miao's cat mark matching `mtty.dev`:
/// glancing pupils, twitching ears, and a periodic breeze lifting the top hat
/// with a surprised "O" expression before settling back into a smile.
@MainActor
struct MiaoCatMarkView: View {
    var size: CGFloat = 38
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    private enum Ease { case linear, easeInOut, easeOut }

    private static let cycleSeconds: Double = 11.0

    var body: some View {
        TimelineView(.animation(paused: reduceMotion)) { context in
            let elapsed = context.date.timeIntervalSinceReferenceDate
            let phase: Double = reduceMotion
                ? 0.78
                : (elapsed.truncatingRemainder(dividingBy: Self.cycleSeconds) + Self.cycleSeconds)
                    .truncatingRemainder(dividingBy: Self.cycleSeconds) / Self.cycleSeconds
            markContent(phase: phase)
        }
        .frame(width: size, height: size)
        .accessibilityHidden(true)
    }

    private func markContent(phase p: Double) -> some View {
        let earLDeg = Self.sample(p, keyframes: Self.earLKeyframes, ease: .easeInOut)
        let earRDeg = Self.sample(p, keyframes: Self.earRKeyframes, ease: .easeInOut)
        let hatDX = Self.sample(p, keyframes: Self.hatDXKeyframes, ease: .easeInOut)
        let hatDY = Self.sample(p, keyframes: Self.hatDYKeyframes, ease: .easeInOut)
        let hatDeg = Self.sample(p, keyframes: Self.hatDegKeyframes, ease: .easeInOut)
        let smileOpacity = Self.sample(p, keyframes: Self.smileOpacityKeyframes, ease: .linear)

        return ZStack {
            Image("CatEarL")
                .resizable()
                .scaledToFit()
                .rotationEffect(.degrees(earLDeg), anchor: UnitPoint(x: 0.2835, y: 0.477))

            Image("CatEarR")
                .resizable()
                .scaledToFit()
                .rotationEffect(.degrees(earRDeg), anchor: UnitPoint(x: 0.7446, y: 0.4729))

            Image("CatHead")
                .resizable()
                .scaledToFit()

            Image("CatSmile")
                .resizable()
                .scaledToFit()
                .opacity(smileOpacity)

            fxCanvas(phase: p)

            Image("CatHat")
                .resizable()
                .scaledToFit()
                .rotationEffect(.degrees(hatDeg), anchor: UnitPoint(x: 0.51, y: 0.31))
                .offset(x: CGFloat(hatDX) * size, y: CGFloat(hatDY) * size)
        }
        .frame(width: size, height: size)
    }

    private func fxCanvas(phase p: Double) -> some View {
        let inkColor = colorScheme == .dark
            ? Color(red: 0.953, green: 0.953, blue: 0.937)
            : Color(red: 0.075, green: 0.075, blue: 0.090)
        let pupilDX = Self.sample(p, keyframes: Self.pupilDXKeyframes, ease: .easeInOut)
        let pupilDY = Self.sample(p, keyframes: Self.pupilDYKeyframes, ease: .easeInOut)
        let pupilScale = Self.sample(p, keyframes: Self.pupilScaleKeyframes, ease: .easeInOut)
        let mouthOpacity = Self.sample(p, keyframes: Self.mouthOpacityKeyframes, ease: .easeOut)
        let mouthScale = Self.sample(p, keyframes: Self.mouthScaleKeyframes, ease: .easeOut)
        let ticksOpacity = Self.sample(p, keyframes: Self.ticksOpacityKeyframes, ease: .easeOut)
        let ticksDX = Self.sample(p, keyframes: Self.ticksDXKeyframes, ease: .easeOut)
        let ticksDY = Self.sample(p, keyframes: Self.ticksDYKeyframes, ease: .easeOut)
        let ticksScale = Self.sample(p, keyframes: Self.ticksScaleKeyframes, ease: .easeOut)

        return Canvas { ctx, canvasSize in
            let s = Double(min(canvasSize.width, canvasSize.height)) / 512.0

            // Left pupil clipped to rotated eye socket.
            var leftCtx = ctx
            leftCtx.clip(to: Self.rotatedEllipse(cx: 226, cy: 292.5, rx: 20.5, ry: 26.8, degrees: -11, scale: s))
            let lrx = 11.5 * pupilScale * s
            let lry = 14.5 * pupilScale * s
            let lcx = (226 + pupilDX) * s
            let lcy = (292.5 + pupilDY) * s
            leftCtx.fill(
                Path(ellipseIn: CGRect(x: lcx - lrx, y: lcy - lry, width: lrx * 2, height: lry * 2)),
                with: .color(inkColor)
            )

            // Right pupil clipped to rotated eye socket.
            var rightCtx = ctx
            rightCtx.clip(to: Self.rotatedEllipse(cx: 300.5, cy: 279, rx: 20.8, ry: 33.8, degrees: 8.5, scale: s))
            let rrx = 12.0 * pupilScale * s
            let rry = 15.5 * pupilScale * s
            let rcx = (300.5 + pupilDX) * s
            let rcy = (279 + pupilDY) * s
            rightCtx.fill(
                Path(ellipseIn: CGRect(x: rcx - rrx, y: rcy - rry, width: rrx * 2, height: rry * 2)),
                with: .color(inkColor)
            )

            // Surprised "O" mouth.
            if mouthOpacity > 0.01 {
                let mrx = 18.0 * mouthScale * s
                let mry = 20.0 * mouthScale * s
                let mcx = 264.0 * s
                let mcy = 390.0 * s
                ctx.stroke(
                    Path(ellipseIn: CGRect(x: mcx - mrx, y: mcy - mry, width: mrx * 2, height: mry * 2)),
                    with: .color(inkColor.opacity(mouthOpacity)),
                    style: StrokeStyle(lineWidth: CGFloat(10.5 * s))
                )
            }

            // Surprise motion ticks above left ear.
            if ticksOpacity > 0.01 {
                let anchorX = 192.0
                let anchorY = 142.0
                func pt(_ x: Double, _ y: Double) -> CGPoint {
                    let sx = anchorX + (x - anchorX) * ticksScale + ticksDX
                    let sy = anchorY + (y - anchorY) * ticksScale + ticksDY
                    return CGPoint(x: sx * s, y: sy * s)
                }
                var ticks = Path()
                ticks.move(to: pt(154, 120))
                ticks.addLine(to: pt(174, 142))
                ticks.move(to: pt(184, 104))
                ticks.addLine(to: pt(192, 132))
                ctx.stroke(
                    ticks,
                    with: .color(inkColor.opacity(ticksOpacity)),
                    style: StrokeStyle(lineWidth: CGFloat(9.0 * s), lineCap: .round)
                )
            }
        }
        .allowsHitTesting(false)
    }

    private static func rotatedEllipse(
        cx: Double,
        cy: Double,
        rx: Double,
        ry: Double,
        degrees: Double,
        scale s: Double
    ) -> Path {
        let base = Path(ellipseIn: CGRect(x: -rx * s, y: -ry * s, width: rx * 2 * s, height: ry * 2 * s))
        let radians = CGFloat(degrees * .pi / 180.0)
        var transform = CGAffineTransform(translationX: CGFloat(cx * s), y: CGFloat(cy * s))
        transform = transform.rotated(by: radians)
        return base.applying(transform)
    }

    private static func sample(_ p: Double, keyframes: [(Double, Double)], ease: Ease) -> Double {
        guard let first = keyframes.first else { return 0 }
        if p <= first.0 { return first.1 }
        for index in 0..<(keyframes.count - 1) {
            let a = keyframes[index]
            let b = keyframes[index + 1]
            if p <= b.0 {
                let span = b.0 - a.0
                guard span > 0 else { return b.1 }
                let raw = max(0, min(1, (p - a.0) / span))
                let t: Double
                switch ease {
                case .linear: t = raw
                case .easeInOut: t = raw * raw * (3 - 2 * raw)
                case .easeOut: t = 1 - (1 - raw) * (1 - raw)
                }
                return a.1 + (b.1 - a.1) * t
            }
        }
        return keyframes.last?.1 ?? first.1
    }

    // Exact 11s keyframe tracks ported from mtty.dev/src/components/site/MiaoMark.astro.
    private static let earLKeyframes: [(Double, Double)] = [
        (0.00, 0), (0.10, 0), (0.12, -10.5), (0.14, 2.5), (0.16, -6.5),
        (0.185, 0), (0.41, 0), (0.44, -10), (0.49, -6.5), (0.54, -9.5),
        (0.63, -4.5), (0.68, 3), (0.715, 0), (1.00, 0),
    ]
    private static let earRKeyframes: [(Double, Double)] = [
        (0.00, 0), (0.24, 0), (0.26, 10.5), (0.28, -2.5), (0.30, 6.5),
        (0.325, 0), (0.41, 0), (0.44, 10.5), (0.50, 7), (0.55, 10),
        (0.63, 5), (0.68, -3), (0.715, 0), (1.00, 0),
    ]
    private static let hatDXKeyframes: [(Double, Double)] = [
        (0.00, 0), (0.40, 0), (0.43, 0.035), (0.48, 0.09), (0.525, 0.115),
        (0.57, 0.075), (0.625, -0.02), (0.67, 0), (0.705, 0), (1.00, 0),
    ]
    private static let hatDYKeyframes: [(Double, Double)] = [
        (0.00, 0), (0.40, 0), (0.43, -0.075), (0.48, -0.175), (0.525, -0.20),
        (0.57, -0.17), (0.625, -0.05), (0.67, 0.014), (0.705, 0), (1.00, 0),
    ]
    private static let hatDegKeyframes: [(Double, Double)] = [
        (0.00, 0), (0.40, 0), (0.43, 9), (0.48, 18), (0.525, 12),
        (0.57, 20), (0.625, -6), (0.67, 1.8), (0.705, 0), (1.00, 0),
    ]
    private static let smileOpacityKeyframes: [(Double, Double)] = [
        (0.00, 1), (0.415, 1), (0.43, 0), (0.635, 0), (0.655, 1), (1.00, 1),
    ]
    private static let pupilDXKeyframes: [(Double, Double)] = [
        (0.00, -10), (0.11, -10), (0.19, 10), (0.31, 10), (0.36, 0), (0.40, 0),
        (0.44, 6), (0.51, 8), (0.57, 5), (0.63, 1), (0.68, 0), (0.82, 0),
        (0.90, -10), (1.00, -10),
    ]
    private static let pupilDYKeyframes: [(Double, Double)] = [
        (0.00, 0), (0.40, 0), (0.44, -11), (0.51, -13), (0.57, -12),
        (0.63, -6), (0.68, 0), (1.00, 0),
    ]
    private static let pupilScaleKeyframes: [(Double, Double)] = [
        (0.00, 1), (0.40, 1), (0.44, 0.8), (0.51, 0.78), (0.57, 0.8),
        (0.63, 0.92), (0.68, 1), (1.00, 1),
    ]
    private static let mouthOpacityKeyframes: [(Double, Double)] = [
        (0.00, 0), (0.415, 0), (0.44, 1), (0.63, 1), (0.655, 0), (1.00, 0),
    ]
    private static let mouthScaleKeyframes: [(Double, Double)] = [
        (0.00, 0.45), (0.415, 0.45), (0.44, 1.08), (0.47, 0.98), (0.60, 0.98),
        (0.63, 0.92), (0.655, 0.45), (1.00, 0.45),
    ]
    private static let ticksOpacityKeyframes: [(Double, Double)] = [
        (0.00, 0), (0.42, 0), (0.445, 1), (0.54, 1), (0.585, 0), (1.00, 0),
    ]
    private static let ticksDXKeyframes: [(Double, Double)] = [
        (0.00, 6), (0.42, 6), (0.445, 0), (0.54, -1), (0.585, -4), (1.00, -4),
    ]
    private static let ticksDYKeyframes: [(Double, Double)] = [
        (0.00, 8), (0.42, 8), (0.445, 0), (0.54, -1), (0.585, -5), (1.00, -5),
    ]
    private static let ticksScaleKeyframes: [(Double, Double)] = [
        (0.00, 0.55), (0.42, 0.55), (0.445, 1.04), (0.54, 1.0), (0.585, 0.92), (1.00, 0.92),
    ]
}

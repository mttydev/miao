import Foundation
import MarkdownUI
import SwiftMath
import SwiftUI
import UIKit

/// Segment of a Markdown chunk after extracting standalone LaTeX display math
/// blocks (`\[ ... \]` and `$$ ... $$`) outside fenced code blocks and inline code.
enum MathMarkdownSegment: Equatable, Sendable {
    case markdown(String)
    case displayMath(String)
}

/// Zero-false-positive LaTeX extractor & preprocessor for Markdown chat replies.
/// - Extracts display math blocks (`\[ ... \]` and `$$ ... $$`) BEFORE `cmark-gfm`
///   can strip `\\` row breaks or unescape `\[` / `\]`.
/// - Rewrites inline math (`\( ... \)` and `$ ... $`) into `miao-math://inline/<base64url>`
///   Markdown inline images rendered synchronously via `SwiftMath` + `UIImage.withBaselineOffset`.
/// - Never touches fenced code blocks (```` ``` ```` / `~~~`) or inline code spans (`` `...` ``),
///   and avoids matching currency like `$5` or `$10 to $20`.
enum MathMarkdownParser {
    static let scheme = "miao-math"

    nonisolated static func containsMathSyntax(_ text: String) -> Bool {
        text.contains("\\(") || text.contains("\\[") || text.contains("$")
    }

    nonisolated static func encodeMathURL(latex: String) -> String {
        let data = Data(latex.utf8)
        let base64 = data.base64EncodedString()
            .replacingOccurrences(of: "+", with: "-")
            .replacingOccurrences(of: "/", with: "_")
            .replacingOccurrences(of: "=", with: "")
        return "\(scheme)://inline/\(base64)"
    }

    nonisolated static func decodeMathURL(_ url: URL) -> String? {
        guard url.scheme?.lowercased() == scheme else { return nil }
        let token = url.lastPathComponent
        guard !token.isEmpty else { return nil }
        var base64 = token
            .replacingOccurrences(of: "-", with: "+")
            .replacingOccurrences(of: "_", with: "/")
        let remainder = base64.count % 4
        if remainder != 0 {
            base64 += String(repeating: "=", count: 4 - remainder)
        }
        guard let data = Data(base64Encoded: base64),
              let decoded = String(data: data, encoding: .utf8),
              !decoded.isEmpty else {
            return nil
        }
        return decoded
    }

    /// Splits Markdown into alternating `.markdown` and `.displayMath` segments,
    /// respecting fenced code blocks and inline code spans.
    nonisolated static func splitSegments(_ input: String) -> [MathMarkdownSegment] {
        guard input.contains("\\[") || input.contains("$$") else {
            return [.markdown(input)]
        }

        let chars = Array(input)
        let n = chars.count
        var segments: [MathMarkdownSegment] = []
        var markdownBuffer = ""
        markdownBuffer.reserveCapacity(input.count)

        var i = 0
        var atLineStart = true
        var activeFenceChar: Character?
        var activeFenceCount = 0
        var inlineCodeTicks = 0

        func flushMarkdown() {
            let trimmed = markdownBuffer.trimmingCharacters(in: .whitespacesAndNewlines)
            if !trimmed.isEmpty {
                segments.append(.markdown(trimmed))
            }
            markdownBuffer.removeAll(keepingCapacity: true)
        }

        while i < n {
            // Check for fenced code block markers at start of a line (up to 3 leading spaces).
            if atLineStart && inlineCodeTicks == 0 {
                var spaces = 0
                while i + spaces < n && spaces < 4 && chars[i + spaces] == " " {
                    spaces += 1
                }
                let pos = i + spaces
                if spaces <= 3 && pos < n && (chars[pos] == "`" || chars[pos] == "~") {
                    let fenceChar = chars[pos]
                    var run = 0
                    while pos + run < n && chars[pos + run] == fenceChar {
                        run += 1
                    }
                    if run >= 3 {
                        var lineEnd = pos + run
                        while lineEnd < n && chars[lineEnd] != "\n" {
                            lineEnd += 1
                        }
                        let rest = String(chars[(pos + run)..<lineEnd])
                        if let current = activeFenceChar {
                            if fenceChar == current && run >= activeFenceCount
                                && rest.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                                activeFenceChar = nil
                                activeFenceCount = 0
                            }
                        } else if fenceChar == "~" || !rest.contains("`") {
                            activeFenceChar = fenceChar
                            activeFenceCount = run
                        }
                        let endWithNewline = lineEnd < n ? lineEnd + 1 : lineEnd
                        markdownBuffer.append(contentsOf: chars[i..<endWithNewline])
                        i = endWithNewline
                        atLineStart = true
                        continue
                    }
                }
            }

            let ch = chars[i]

            if activeFenceChar != nil {
                markdownBuffer.append(ch)
                atLineStart = (ch == "\n")
                i += 1
                continue
            }

            // Track inline code spans so we never touch math delimiters inside backticks.
            if ch == "`" {
                var j = i
                while j < n && chars[j] == "`" { j += 1 }
                let run = j - i
                if inlineCodeTicks == 0 {
                    if hasMatchingBacktickRun(chars, from: j, run: run) {
                        inlineCodeTicks = run
                    }
                } else if run == inlineCodeTicks {
                    inlineCodeTicks = 0
                }
                markdownBuffer.append(contentsOf: chars[i..<j])
                atLineStart = false
                i = j
                continue
            }

            if inlineCodeTicks > 0 {
                markdownBuffer.append(ch)
                atLineStart = (ch == "\n")
                i += 1
                continue
            }

            // Match display math: \[ ... \]
            if ch == "\\" && i + 1 < n && chars[i + 1] == "[" {
                if let closeIdx = findClosingDisplayBracket(chars, from: i + 2) {
                    let latex = String(chars[(i + 2)..<closeIdx]).trimmingCharacters(in: .whitespacesAndNewlines)
                    if !latex.isEmpty {
                        flushMarkdown()
                        segments.append(.displayMath(latex))
                        i = closeIdx + 2
                        atLineStart = (i < n && chars[i] == "\n")
                        continue
                    }
                }
            }

            // Match display math: $$ ... $$ (not escaped \$)
            if ch == "$" && i + 1 < n && chars[i + 1] == "$" && (i == 0 || chars[i - 1] != "\\") {
                if let closeIdx = findClosingDoubleDollar(chars, from: i + 2) {
                    let latex = String(chars[(i + 2)..<closeIdx]).trimmingCharacters(in: .whitespacesAndNewlines)
                    if !latex.isEmpty {
                        flushMarkdown()
                        segments.append(.displayMath(latex))
                        i = closeIdx + 2
                        atLineStart = (i < n && chars[i] == "\n")
                        continue
                    }
                }
            }

            markdownBuffer.append(ch)
            atLineStart = (ch == "\n")
            i += 1
        }

        flushMarkdown()
        return segments.isEmpty ? [.markdown(input)] : segments
    }

    /// Rewrites inline math (`\( ... \)` and `$ ... $`) outside code blocks/spans
    /// into Markdown inline images (`![math](miao-math://inline/<base64url>)`).
    nonisolated static func replaceInlineMathWithImageLinks(_ input: String) -> String {
        guard input.contains("\\(") || input.contains("$") else { return input }

        let chars = Array(input)
        let n = chars.count
        var output = ""
        output.reserveCapacity(input.count + 64)

        var i = 0
        var atLineStart = true
        var activeFenceChar: Character?
        var activeFenceCount = 0
        var inlineCodeTicks = 0

        while i < n {
            if atLineStart && inlineCodeTicks == 0 {
                var spaces = 0
                while i + spaces < n && spaces < 4 && chars[i + spaces] == " " {
                    spaces += 1
                }
                let pos = i + spaces
                if spaces <= 3 && pos < n && (chars[pos] == "`" || chars[pos] == "~") {
                    let fenceChar = chars[pos]
                    var run = 0
                    while pos + run < n && chars[pos + run] == fenceChar {
                        run += 1
                    }
                    if run >= 3 {
                        var lineEnd = pos + run
                        while lineEnd < n && chars[lineEnd] != "\n" {
                            lineEnd += 1
                        }
                        let rest = String(chars[(pos + run)..<lineEnd])
                        if let current = activeFenceChar {
                            if fenceChar == current && run >= activeFenceCount
                                && rest.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                                activeFenceChar = nil
                                activeFenceCount = 0
                            }
                        } else if fenceChar == "~" || !rest.contains("`") {
                            activeFenceChar = fenceChar
                            activeFenceCount = run
                        }
                        let endWithNewline = lineEnd < n ? lineEnd + 1 : lineEnd
                        output.append(contentsOf: chars[i..<endWithNewline])
                        i = endWithNewline
                        atLineStart = true
                        continue
                    }
                }
            }

            let ch = chars[i]

            if activeFenceChar != nil {
                output.append(ch)
                atLineStart = (ch == "\n")
                i += 1
                continue
            }

            if ch == "`" {
                var j = i
                while j < n && chars[j] == "`" { j += 1 }
                let run = j - i
                if inlineCodeTicks == 0 {
                    if hasMatchingBacktickRun(chars, from: j, run: run) {
                        inlineCodeTicks = run
                    }
                } else if run == inlineCodeTicks {
                    inlineCodeTicks = 0
                }
                output.append(contentsOf: chars[i..<j])
                atLineStart = false
                i = j
                continue
            }

            if inlineCodeTicks > 0 {
                output.append(ch)
                atLineStart = (ch == "\n")
                i += 1
                continue
            }

            // Match inline math: \( ... \)
            if ch == "\\" && i + 1 < n && chars[i + 1] == "(" {
                if let closeIdx = findClosingInlineParen(chars, from: i + 2) {
                    let latex = String(chars[(i + 2)..<closeIdx]).trimmingCharacters(in: .whitespacesAndNewlines)
                    if !latex.isEmpty {
                        output.append("![math](\(encodeMathURL(latex: latex)))")
                        i = closeIdx + 2
                        atLineStart = false
                        continue
                    }
                }
            }

            // Match inline math: $ ... $ (single dollar, not $$ and not escaped \$)
            if ch == "$"
                && (i == 0 || (chars[i - 1] != "\\" && !(chars[i - 1].isASCII && chars[i - 1].isNumber)))
                && (i + 1 < n && chars[i + 1] != "$") {
                if let closeIdx = findClosingSingleDollar(chars, from: i + 1) {
                    let latex = String(chars[(i + 1)..<closeIdx])
                    if isLikelyInlineMath(latex) {
                        output.append("![math](\(encodeMathURL(latex: latex)))")
                        i = closeIdx + 1
                        atLineStart = false
                        continue
                    }
                }
            }

            output.append(ch)
            atLineStart = (ch == "\n")
            i += 1
        }

        return output
    }

    private nonisolated static func hasMatchingBacktickRun(_ chars: [Character], from start: Int, run: Int) -> Bool {
        var k = start
        let n = chars.count
        while k < n {
            if chars[k] == "`" {
                var m = k
                while m < n && chars[m] == "`" { m += 1 }
                if m - k == run { return true }
                k = m
            } else if chars[k] == "\n" {
                return false
            } else {
                k += 1
            }
        }
        return false
    }

    private nonisolated static func findClosingDisplayBracket(_ chars: [Character], from start: Int) -> Int? {
        var j = start
        let n = chars.count
        while j + 1 < n {
            if chars[j] == "\\" && chars[j + 1] == "]" {
                // Ensure the backslash itself is not escaped (even number of preceding backslashes).
                var backslashes = 0
                var k = j - 1
                while k >= start && chars[k] == "\\" {
                    backslashes += 1
                    k -= 1
                }
                if backslashes % 2 == 0 {
                    return j
                }
            }
            j += 1
        }
        return nil
    }

    private nonisolated static func findClosingDoubleDollar(_ chars: [Character], from start: Int) -> Int? {
        var j = start
        let n = chars.count
        while j + 1 < n {
            if chars[j] == "$" && chars[j + 1] == "$" {
                if j == start || chars[j - 1] != "\\" {
                    return j
                }
            }
            j += 1
        }
        return nil
    }

    private nonisolated static func findClosingInlineParen(_ chars: [Character], from start: Int) -> Int? {
        var j = start
        let n = chars.count
        while j + 1 < n {
            if chars[j] == "\n" { return nil }
            if chars[j] == "\\" && chars[j + 1] == ")" {
                var backslashes = 0
                var k = j - 1
                while k >= start && chars[k] == "\\" {
                    backslashes += 1
                    k -= 1
                }
                if backslashes % 2 == 0 {
                    return j
                }
            }
            j += 1
        }
        return nil
    }

    private nonisolated static func findClosingSingleDollar(_ chars: [Character], from start: Int) -> Int? {
        let n = chars.count
        guard start < n else { return nil }
        if chars[start].isWhitespace || chars[start] == "\n" { return nil }
        var j = start
        while j < n {
            let c = chars[j]
            if c == "\n" { return nil }
            if c == "\\" && j + 1 < n {
                j += 2
                continue
            }
            if c == "$" {
                if j > start && chars[j - 1].isWhitespace { return nil }
                if j + 1 < n && chars[j + 1] == "$" { return nil }
                if j + 1 < n && chars[j + 1].isASCII && chars[j + 1].isNumber { return nil }
                return j
            }
            j += 1
        }
        return nil
    }

    private nonisolated static func isLikelyInlineMath(_ raw: String) -> Bool {
        let trimmed = raw.trimmingCharacters(in: .whitespaces)
        guard !trimmed.isEmpty, trimmed.count <= 240 else { return false }
        // Avoid treating currency prose like "$10 to $20" as inline math.
        if let first = trimmed.first, first.isASCII && first.isNumber, trimmed.contains(" ") {
            let mathIndicators: Set<Character> = ["=", "+", "-", "*", "/", "^", "_", "\\", "<", ">", "(", ")", "[", "]", "{", "}"]
            if !trimmed.contains(where: { mathIndicators.contains($0) }) {
                return false
            }
        }
        return true
    }
}

/// `@MainActor` LRU cache of vector-rasterized `SwiftMath` images for both inline
/// and display equations so scrolling `List` cells never re-typesets formulas.
@MainActor
final class MathImageCache {
    static let shared = MathImageCache()

    private struct Key: Hashable {
        let latex: String
        let fontSize: Int
        let isDark: Bool
        let isDisplay: Bool
    }

    private var entries: [Key: UIImage] = [:]
    private var order: [Key] = []
    private let capacity = 512

    func renderDisplay(latex: String, fontSize: CGFloat = 18, isDark: Bool) -> UIImage? {
        let key = Key(latex: latex, fontSize: Int(fontSize.rounded()), isDark: isDark, isDisplay: true)
        if let cached = entries[key] {
            return cached
        }
        let color = resolvedLabelColor(isDark: isDark)
        guard let (image, _) = typeset(latex: latex, fontSize: fontSize, color: color, mode: .display) else {
            return nil
        }
        store(image, for: key)
        return image
    }

    func renderInline(latex: String, fontSize: CGFloat = 16, isDark: Bool) -> UIImage {
        let key = Key(latex: latex, fontSize: Int(fontSize.rounded()), isDark: isDark, isDisplay: false)
        if let cached = entries[key] {
            return cached
        }
        let color = resolvedLabelColor(isDark: isDark)
        if let (image, layout) = typeset(latex: latex, fontSize: fontSize, color: color, mode: .text) {
            let aligned: UIImage
            if let layout {
                let rawHeight = max(layout.ascent + layout.descent, fontSize / 2)
                let baselineFromBottom = max(0, (image.size.height - rawHeight) / 2 + layout.descent)
                aligned = image.withBaselineOffset(fromBottom: baselineFromBottom)
            } else {
                aligned = image
            }
            store(aligned, for: key)
            return aligned
        }
        let fallback = renderTextFallbackImage(latex, fontSize: fontSize, color: color)
        store(fallback, for: key)
        return fallback
    }

    private func typeset(
        latex: String,
        fontSize: CGFloat,
        color: UIColor,
        mode: MTMathUILabelMode
    ) -> (UIImage, MathImage.LayoutInfo?)? {
        var primary = MathImage(
            latex: latex,
            fontSize: fontSize,
            textColor: color,
            labelMode: mode,
            textAlignment: mode == .display ? .center : .left
        )
        let (err, img, info) = primary.asImage()
        if err == nil, let img {
            return (img, info)
        }
        let normalized = Self.normalizeFallbackLatex(latex)
        if normalized != latex {
            var retry = MathImage(
                latex: normalized,
                fontSize: fontSize,
                textColor: color,
                labelMode: mode,
                textAlignment: mode == .display ? .center : .left
            )
            let (err2, img2, info2) = retry.asImage()
            if err2 == nil, let img2 {
                return (img2, info2)
            }
        }
        return nil
    }

    private static func normalizeFallbackLatex(_ input: String) -> String {
        var s = input
        // Replace common macros that occasionally trip strict TeX parsers.
        s = s.replacingOccurrences(of: "\\dfrac", with: "\\frac")
        s = s.replacingOccurrences(of: "\\tfrac", with: "\\frac")
        s = s.replacingOccurrences(of: "\\allowbreak", with: "")
        // Strip trailing \\ right before \end{...}
        if let regex = try? NSRegularExpression(pattern: #"\\\\\s*(?=\\end\{)"#) {
            let range = NSRange(s.startIndex..<s.endIndex, in: s)
            s = regex.stringByReplacingMatches(in: s, range: range, withTemplate: "")
        }
        return s
    }

    private func resolvedLabelColor(isDark: Bool) -> UIColor {
        UIColor.label.resolvedColor(
            with: UITraitCollection(userInterfaceStyle: isDark ? .dark : .light)
        )
    }

    private func renderTextFallbackImage(_ text: String, fontSize: CGFloat, color: UIColor) -> UIImage {
        let font = UIFont.monospacedSystemFont(ofSize: max(13, fontSize - 1), weight: .regular)
        let attrs: [NSAttributedString.Key: Any] = [.font: font, .foregroundColor: color]
        let ns = text as NSString
        let size = ns.size(withAttributes: attrs)
        let padded = CGSize(width: max(1, ceil(size.width) + 2), height: max(1, ceil(size.height)))
        let renderer = UIGraphicsImageRenderer(size: padded)
        let image = renderer.image { _ in
            ns.draw(at: CGPoint(x: 1, y: 0), withAttributes: attrs)
        }
        return image.withBaselineOffset(fromBottom: max(0, -font.descender))
    }

    private func store(_ image: UIImage, for key: Key) {
        entries[key] = image
        order.append(key)
        if order.count > capacity {
            let evicted = order.removeFirst()
            entries.removeValue(forKey: evicted)
        }
    }
}

/// Renders standalone LaTeX display math blocks (`\[ ... \]` and `$$ ... $$`),
/// centering equations that fit and enabling horizontal pan for wide formulas.
struct DisplayMathView: View {
    let latex: String
    var isDisplayMode: Bool = true
    @Environment(\.colorScheme) private var colorScheme

    var body: some View {
        let isDark = colorScheme == .dark
        let image: UIImage? = isDisplayMode
            ? MathImageCache.shared.renderDisplay(latex: latex, fontSize: 18, isDark: isDark)
            : MathImageCache.shared.renderInline(latex: latex, fontSize: 16, isDark: isDark)
        if let image {
            ViewThatFits(in: .horizontal) {
                HStack(spacing: 0) {
                    Spacer(minLength: 0)
                    Image(uiImage: image)
                    Spacer(minLength: 0)
                }
                ScrollView(.horizontal, showsIndicators: false) {
                    Image(uiImage: image)
                        .padding(.horizontal, 4)
                }
            }
            .padding(.vertical, isDisplayMode ? 6 : 2)
        } else {
            Text(latex)
                .font(.system(size: 14, design: .monospaced))
                .foregroundStyle(.primary)
                .textSelection(.enabled)
                .fixedSize(horizontal: false, vertical: true)
                .padding(.vertical, 4)
        }
    }
}

struct MiaoMathInlineImageProvider: InlineImageProvider, Sendable {
    let isDark: Bool

    func image(with url: URL, label: String) async throws -> Image {
        if url.scheme?.lowercased() == MathMarkdownParser.scheme,
           let latex = MathMarkdownParser.decodeMathURL(url) {
            let uiImage = await MainActor.run {
                MathImageCache.shared.renderInline(latex: latex, fontSize: 16, isDark: isDark)
            }
            return Image(uiImage: uiImage)
        }
        return try await DefaultInlineImageProvider.default.image(with: url, label: label)
    }
}

struct MiaoMathBlockImageProvider: ImageProvider, Sendable {
    let isDark: Bool

    @ViewBuilder
    func makeImage(url: URL?) -> some View {
        if let url,
           url.scheme?.lowercased() == MathMarkdownParser.scheme,
           let latex = MathMarkdownParser.decodeMathURL(url) {
            DisplayMathView(latex: latex, isDisplayMode: false)
        } else {
            DefaultImageProvider.default.makeImage(url: url)
        }
    }
}

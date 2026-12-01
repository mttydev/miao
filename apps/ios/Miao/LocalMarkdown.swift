import MarkdownUI
import SwiftUI

/// Assistant output rendered as Markdown with fenced code blocks.
///
/// MarkdownUI parses per rendered value and paints with SwiftUI primitives; the
/// enclosing `LazyVStack` only builds visible rows, so a long transcript does not
/// pay for paragraphs that are off screen.
struct LocalMarkdown: View {
    let text: String

    /// GitHub's text style paints `.background` behind the whole Markdown block,
    /// which reads as a white box inside the reply's own bubble. Keep the
    /// typography but drop that fill. A caller-level `markdownTextStyle` cannot
    /// win here: the theme's text style is appended after it.
    private var theme: Theme {
        Theme.gitHub.text {
            BackgroundColor(nil)
            FontSize(16)
        }
    }

    var body: some View {
        Markdown(text)
            .markdownTheme(theme)
            .textSelection(.enabled)
    }
}

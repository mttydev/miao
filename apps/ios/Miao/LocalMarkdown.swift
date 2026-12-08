import MarkdownUI
import SwiftUI
import UIKit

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

/// Inline non-scrolling UIKit text view used when the user double-taps a
/// message bubble so native iOS blue drag-handle selection and system
/// copy/lookup/translate menus appear directly inside the bubble without
/// opening a separate sheet.
struct InlineSelectableTextView: UIViewRepresentable {
    let text: String
    var textColor: UIColor = .label
    var tintColor: UIColor = .systemBlue
    var autoSelectAll: Bool = true

    func makeUIView(context: Context) -> UITextView {
        let view = UITextView()
        view.isEditable = false
        view.isSelectable = true
        view.isScrollEnabled = false
        view.backgroundColor = .clear
        view.font = UIFont.preferredFont(forTextStyle: .body)
        view.adjustsFontForContentSizeCategory = true
        view.textColor = textColor
        view.tintColor = tintColor
        view.dataDetectorTypes = [.link]
        view.textContainerInset = .zero
        view.textContainer.lineFragmentPadding = 0
        view.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        view.text = text
        if autoSelectAll, !text.isEmpty {
            Task { @MainActor in
                guard view.window != nil else { return }
                view.becomeFirstResponder()
                if view.selectedRange.length == 0 {
                    view.selectAll(nil)
                }
            }
        }
        return view
    }

    func updateUIView(_ uiView: UITextView, context: Context) {
        if uiView.text != text {
            uiView.text = text
        }
        if uiView.textColor != textColor {
            uiView.textColor = textColor
        }
        if uiView.tintColor != tintColor {
            uiView.tintColor = tintColor
        }
    }

    func sizeThatFits(_ proposal: ProposedViewSize, uiView: UITextView, context: Context) -> CGSize {
        let proposedWidth = proposal.width ?? uiView.bounds.width
        let maxWidth = proposedWidth > 0 ? proposedWidth : 280
        let fitted = uiView.sizeThatFits(CGSize(width: maxWidth, height: .greatestFiniteMagnitude))
        return CGSize(width: min(maxWidth, ceil(fitted.width)), height: ceil(fitted.height))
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

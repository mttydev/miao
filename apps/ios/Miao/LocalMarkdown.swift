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

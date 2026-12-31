import ActivityKit
import SwiftUI
import WidgetKit

@main
struct MiaoLiveActivityBundle: WidgetBundle {
    var body: some Widget {
        MiaoTurnLiveActivity()
    }
}

struct MiaoTurnLiveActivity: Widget {
    var body: some WidgetConfiguration {
        ActivityConfiguration(for: MiaoTurnAttributes.self) { context in
            lockScreenView(context: context)
                .widgetURL(deepLink(for: context.attributes.sessionID))
        } dynamicIsland: { context in
            DynamicIsland {
                DynamicIslandExpandedRegion(.leading) {
                    Image(systemName: context.state.phase == .completed ? "checkmark.circle.fill" : "sparkles")
                        .font(.title3.weight(.semibold))
                        .foregroundStyle(context.state.phase == .completed ? Color.green : Color.blue)
                        .padding(.leading, 4)
                }
                DynamicIslandExpandedRegion(.trailing) {
                    Text(trailingBadge(for: context.state))
                        .font(.caption.weight(.semibold).monospacedDigit())
                        .foregroundStyle(context.state.phase == .completed ? Color.green : Color.secondary)
                        .padding(.trailing, 4)
                }
                DynamicIslandExpandedRegion(.bottom) {
                    VStack(alignment: .leading, spacing: 4) {
                        HStack(spacing: 6) {
                            Text(context.state.phase == .completed ? "Miao 回复已完成" : "Miao 正在回复")
                                .font(.subheadline.weight(.semibold))
                                .lineLimit(1)
                            if !context.attributes.sessionTitle.isEmpty {
                                Text("· \(context.attributes.sessionTitle)")
                                    .font(.caption)
                                    .foregroundStyle(.secondary)
                                    .lineLimit(1)
                            }
                        }
                        Text(expandedDetail(for: context.state))
                            .font(.caption)
                            .foregroundStyle(.secondary)
                            .lineLimit(2)
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(.horizontal, 4)
                    .padding(.bottom, 2)
                }
            } compactLeading: {
                Image(systemName: context.state.phase == .completed ? "checkmark.circle.fill" : "sparkles")
                    .font(.caption.weight(.semibold))
                    .foregroundStyle(context.state.phase == .completed ? Color.green : Color.blue)
            } compactTrailing: {
                Text(compactLabel(for: context.state))
                    .font(.caption2.weight(.medium).monospacedDigit())
                    .foregroundStyle(context.state.phase == .completed ? Color.green : Color.secondary)
                    .lineLimit(1)
            } minimal: {
                Image(systemName: context.state.phase == .completed ? "checkmark.circle.fill" : "sparkles")
                    .font(.caption2.weight(.semibold))
                    .foregroundStyle(context.state.phase == .completed ? Color.green : Color.blue)
            }
            .widgetURL(deepLink(for: context.attributes.sessionID))
            .keylineTint(context.state.phase == .completed ? Color.green : Color.blue)
        }
    }

    @ViewBuilder
    private func lockScreenView(context: ActivityViewContext<MiaoTurnAttributes>) -> some View {
        HStack(spacing: 12) {
            Image(systemName: context.state.phase == .completed ? "checkmark.circle.fill" : "sparkles")
                .font(.title3.weight(.semibold))
                .foregroundStyle(context.state.phase == .completed ? Color.green : Color.blue)
            VStack(alignment: .leading, spacing: 2) {
                Text(context.state.phase == .completed ? "Miao 回复已完成" : "Miao 正在回复")
                    .font(.subheadline.weight(.semibold))
                    .lineLimit(1)
                Text(expandedDetail(for: context.state))
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .lineLimit(2)
            }
            Spacer(minLength: 4)
            Text(trailingBadge(for: context.state))
                .font(.caption.weight(.semibold).monospacedDigit())
                .foregroundStyle(context.state.phase == .completed ? Color.green : Color.secondary)
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 12)
        .activityBackgroundTint(Color.black.opacity(0.85))
        .activitySystemActionForegroundColor(Color.white)
    }

    private func compactLabel(for state: MiaoTurnAttributes.ContentState) -> String {
        switch state.phase {
        case .completed:
            return "完成"
        case .running, .backgrounded:
            if state.charCount > 0 {
                return "\(state.charCount)字"
            }
            return "生成中"
        }
    }

    private func trailingBadge(for state: MiaoTurnAttributes.ContentState) -> String {
        switch state.phase {
        case .completed:
            return state.charCount > 0 ? "\(state.charCount) 字" : "已完成"
        case .running:
            return state.charCount > 0 ? "\(state.charCount) 字" : "思考中"
        case .backgrounded:
            return state.charCount > 0 ? "\(state.charCount) 字" : "后台中"
        }
    }

    private func expandedDetail(for state: MiaoTurnAttributes.ContentState) -> String {
        let trimmed = state.detail.trimmingCharacters(in: .whitespacesAndNewlines)
        if !trimmed.isEmpty { return trimmed }
        switch state.phase {
        case .completed:
            return "点击查看完整回复"
        case .running:
            return state.charCount > 0 ? "已生成 \(state.charCount) 字…" : "正在生成回复…"
        case .backgrounded:
            return state.charCount > 0 ? "已生成 \(state.charCount) 字，后台继续中…" : "正在后台继续生成…"
        }
    }

    private func deepLink(for sessionID: String) -> URL? {
        URL(string: "miao://local-session/\(sessionID)")
    }
}

import SwiftUI
import MiaoCore

@MainActor
enum MessageTimestamp {
    static func compact(_ date: Date?) -> String? {
        guard let date else { return nil }
        let calendar = Calendar.current
        if calendar.isDateInToday(date) { return clock.string(from: date) }
        let sameYear = calendar.component(.year, from: date) == calendar.component(.year, from: Date())
        return (sameYear ? dateTime : full).string(from: date)
    }

    private static let clock: DateFormatter = {
        let formatter = DateFormatter()
        formatter.dateFormat = "HH:mm"
        return formatter
    }()

    private static let dateTime: DateFormatter = {
        let formatter = DateFormatter()
        formatter.dateFormat = "MM/dd HH:mm"
        return formatter
    }()

    private static let full: DateFormatter = {
        let formatter = DateFormatter()
        formatter.dateFormat = "yyyy/MM/dd HH:mm"
        return formatter
    }()
}

struct MessageTimeLabel: View {
    let date: Date?

    var body: some View {
        if let text = MessageTimestamp.compact(date) {
            Text(text)
                .font(.caption2)
                .foregroundStyle(.secondary)
        }
    }
}

extension JSONValue {
    var messageCreatedDate: Date? {
        guard let ms = self["time"]?["created"]?.number, ms > 0 else { return nil }
        return Date(timeIntervalSince1970: ms / 1000)
    }
}

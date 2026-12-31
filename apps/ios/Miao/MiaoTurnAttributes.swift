import ActivityKit
import Foundation

struct MiaoTurnAttributes: ActivityAttributes, Sendable {
    enum Phase: String, Codable, Hashable, Sendable {
        case running
        case backgrounded
        case completed
    }

    struct ContentState: Codable, Hashable, Sendable {
        var phase: Phase
        var charCount: Int
        var detail: String
    }

    var sessionID: String
    var sessionTitle: String
}

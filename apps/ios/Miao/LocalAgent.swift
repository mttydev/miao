import Foundation
import MCP
import UIKit
import Observation

/// On-device assistant: it talks to a provider the owner configured on the phone
/// and runs its tools against the app's own sandbox. Nothing here needs a
/// computer, an account, or the relay.
struct LocalProvider: Codable, Sendable, Equatable, Identifiable {
    var id = UUID()
    var name: String = ""
    var baseURL: String = ""
    var apiKey: String = ""
    var model: String = ""
}

struct LocalMessage: Codable, Sendable, Equatable, Identifiable {
    enum Role: String, Codable, Sendable { case user, assistant, tool }
    var id = UUID()
    var role: Role
    var text: String
    var toolName: String?
    /// Base64 JPEG, downscaled before it is stored, for multimodal turns.
    var images: [String] = []
    /// Workspace-relative paths written during this turn (shown as ChatGPT-style preview/download cards).
    var files: [String] = []

    init(
        id: UUID = UUID(),
        role: Role,
        text: String,
        toolName: String? = nil,
        images: [String] = [],
        files: [String] = []
    ) {
        self.id = id
        self.role = role
        self.text = text
        self.toolName = toolName
        self.images = images
        self.files = files
    }

    private enum CodingKeys: String, CodingKey {
        case id, role, text, toolName, images, files
    }

    init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        id = try container.decodeIfPresent(UUID.self, forKey: .id) ?? UUID()
        role = try container.decode(Role.self, forKey: .role)
        text = try container.decode(String.self, forKey: .text)
        toolName = try container.decodeIfPresent(String.self, forKey: .toolName)
        images = try container.decodeIfPresent([String].self, forKey: .images) ?? []
        files = try container.decodeIfPresent([String].self, forKey: .files) ?? []
    }
}

struct LocalSessionGroup: Codable, Sendable, Equatable, Identifiable {
    var id = UUID()
    var name: String
    var created = Date()
}

struct LocalSession: Codable, Sendable, Equatable, Identifiable {
    var id = UUID()
    var title = ""
    var groupID: UUID?
    var messages: [LocalMessage] = []
    var updated = Date()
}

struct LocalApproval: Identifiable, Sendable, Equatable {
    let id = UUID()
    let tool: String
    let detail: String
}

@MainActor @Observable
final class LocalAgent {
    private(set) var providers: [LocalProvider] = []
    /// Optional MCP server reachable over HTTP; stdio is unavailable on iOS.
    private(set) var mcpURL: String?
    var mcpError: String?
    private var mcpClient: Client?
    private var mcpTools: [Tool] = []
    private(set) var selectedID: UUID?
    private(set) var groups: [LocalSessionGroup] = []
    private(set) var sessions: [LocalSession] = []
    private(set) var currentID: UUID?

    var currentSession: LocalSession? {
        sessions.first { $0.id == currentID }
    }

    /// Title of the active Session for the navigation bar; falls back cleanly
    /// before the first user turn names it.
    var currentTitle: String {
        let raw = currentSession?.title.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        return raw.isEmpty ? String(localized: "新会话") : raw
    }

    /// Transcript of the selected Session; mutating it keeps the Session's
    /// ordering and its derived title in step.
    var messages: [LocalMessage] {
        get { sessions.first { $0.id == currentID }?.messages ?? [] }
        set {
            guard let index = sessions.firstIndex(where: { $0.id == currentID }) else { return }
            sessions[index].messages = newValue
            sessions[index].updated = Date()
            if sessions[index].title.isEmpty, let first = newValue.first(where: { $0.role == .user }) {
                sessions[index].title = String(first.text.prefix(30))
            }
        }
    }
    private(set) var busy = false
    var error: String?
    /// A tool the owner has not yet allowed. The run waits here.
    private(set) var approval: LocalApproval?
    /// An interactive question raised by the local model via `ask_question`.
    private(set) var pendingQuestion: QuestionPromptRequest?
    /// Tools run without asking by default — interruptions lose the task's
    /// momentum. Turn the toggle off to gate writes and network calls behind
    /// per-call approvals; they stay inside the sandbox either way.
    var autoAllowTools = (UserDefaults.standard.object(forKey: "localAutoAllowTools") as? Bool) ?? true {
        didSet { UserDefaults.standard.set(autoAllowTools, forKey: "localAutoAllowTools") }
    }
    private var decision: CheckedContinuation<Bool, Never>?
    private var questionContinuation: CheckedContinuation<String, Never>?

    /// The provider the next turn uses. Kept as a value so a partially filled
    /// row in the editor never becomes the active one by accident.
    var provider: LocalProvider {
        providers.first { $0.id == selectedID } ?? LocalProvider()
    }

    /// Every tool resolves inside this directory, so a path from the model can
    /// never escape the app's own storage.
    let workspace: URL
    private var task: Task<Void, Never>?
    private var backgroundTaskID: UIBackgroundTaskIdentifier = .invalid
    /// Set when an existing on-disk file could not be read during startup (for
    /// example, iOS prewarming the app while the device is locked under the old
    /// `.completeFileProtection` class). While blocked, writes are suppressed so
    /// an unreadable file is never overwritten with an empty default.
    private var configLoadBlocked = false
    private var groupsLoadBlocked = false
    private var historyLoadBlocked = false

    private static let writeOptions: Data.WritingOptions = [
        .atomic,
        .completeFileProtectionUntilFirstUserAuthentication,
    ]

    init() {
        let support = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
        workspace = support.appendingPathComponent("LocalAgent/workspace", isDirectory: true)
        try? FileManager.default.createDirectory(at: workspace, withIntermediateDirectories: true)
        load()
        importFromEnvironment()
    }

    var ready: Bool { !provider.model.isEmpty && !provider.apiKey.isEmpty && !provider.baseURL.isEmpty }

    // MARK: persistence

    private struct Stored: Codable { var providers: [LocalProvider]; var selected: UUID?; var mcp: String? }

    private enum LoadResult<T> {
        case loaded(T)
        case missing
        case unreadable
        case corrupt
    }

    private var configURL: URL {
        FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
            .appendingPathComponent("LocalAgent/config.json")
    }
    private var historyURL: URL { configURL.deletingLastPathComponent().appendingPathComponent("sessions.json") }
    private var backupHistoryURL: URL { configURL.deletingLastPathComponent().appendingPathComponent("sessions.backup.json") }
    private var groupsURL: URL { configURL.deletingLastPathComponent().appendingPathComponent("groups.json") }
    private var legacyHistoryURL: URL { configURL.deletingLastPathComponent().appendingPathComponent("history.json") }

    func save(_ next: LocalProvider) {
        if let index = providers.firstIndex(where: { $0.id == next.id }) { providers[index] = next }
        else { providers.append(next) }
        if selectedID == nil { selectedID = next.id }
        store()
    }

    func select(_ id: UUID?) {
        selectedID = id
        store()
    }

    func setMCP(_ raw: String) async {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        mcpURL = trimmed.isEmpty ? nil : trimmed
        mcpClient = nil
        mcpTools = []
        store()
        await refreshMCP()
    }

    func refreshMCP() async {
        guard let raw = mcpURL, let url = URL(string: raw) else { return }
        mcpError = nil
        do {
            let client = Client(name: "miao-local", version: "1")
            _ = try await client.connect(transport: HTTPClientTransport(endpoint: url))
            mcpTools = try await client.listTools().tools
            mcpClient = client
        } catch {
            mcpTools = []
            mcpClient = nil
            mcpError = error.localizedDescription
        }
    }

    func remove(_ id: UUID) {
        providers.removeAll { $0.id == id }
        if selectedID == id { selectedID = providers.first?.id }
        store()
    }

    private func migrateFileProtection(at url: URL) {
        try? FileManager.default.setAttributes(
            [.protectionKey: FileProtectionType.completeUntilFirstUserAuthentication],
            ofItemAtPath: url.path
        )
    }

    private func readProtectedJSON<T: Decodable>(_ type: T.Type, from url: URL) -> LoadResult<T> {
        guard FileManager.default.fileExists(atPath: url.path) else { return .missing }
        let data: Data
        do {
            data = try Data(contentsOf: url)
        } catch {
            return .unreadable
        }
        guard !data.isEmpty else { return .corrupt }
        guard let decoded = try? JSONDecoder().decode(T.self, from: data) else {
            return .corrupt
        }
        migrateFileProtection(at: url)
        return .loaded(decoded)
    }

    private func quarantineCorruptFile(at url: URL) {
        guard FileManager.default.fileExists(atPath: url.path) else { return }
        let stamp = Int(Date().timeIntervalSince1970)
        let copyURL = url.deletingLastPathComponent()
            .appendingPathComponent("\(url.deletingPathExtension().lastPathComponent).corrupt-\(stamp).json")
        try? FileManager.default.copyItem(at: url, to: copyURL)
    }

    private func store() {
        guard !configLoadBlocked else { return }
        guard let data = try? JSONEncoder().encode(Stored(providers: providers, selected: selectedID, mcp: mcpURL)) else { return }
        try? FileManager.default.createDirectory(at: configURL.deletingLastPathComponent(),
                                                 withIntermediateDirectories: true)
        try? data.write(to: configURL, options: Self.writeOptions)
    }

    /// One-shot import so a desktop can hand the phone its providers without the
    /// credentials ever entering the repository: launch with
    /// `MIAO_LOCAL_PROVIDERS=<base64 JSON array>`, then the variable is ignored.
    private func importFromEnvironment() {
        guard !configLoadBlocked, providers.isEmpty,
              let raw = ProcessInfo.processInfo.environment["MIAO_LOCAL_PROVIDERS"],
              let data = Data(base64Encoded: raw),
              let imported = try? JSONDecoder().decode([LocalProvider].self, from: data),
              !imported.isEmpty
        else { return }
        providers = imported
        selectedID = imported.first?.id
        store()
        print("miao-local-import:\(imported.count)")
    }

    /// Retries loading any file that was blocked during locked-screen startup or
    /// iOS app prewarming once protected data becomes available.
    func reloadProtectedDataIfNeeded() {
        guard configLoadBlocked || groupsLoadBlocked || historyLoadBlocked else { return }
        let pendingNonEmpty = sessions.filter { !$0.messages.isEmpty || !$0.title.isEmpty }
        load()
        if !historyLoadBlocked, !pendingNonEmpty.isEmpty {
            let existingIDs = Set(sessions.map(\.id))
            let missing = pendingNonEmpty.filter { !existingIDs.contains($0.id) }
            if !missing.isEmpty {
                sessions.insert(contentsOf: missing, at: 0)
                currentID = missing.first?.id ?? currentID
                persist()
            }
        }
    }

    private func load() {
        switch readProtectedJSON(Stored.self, from: configURL) {
        case .loaded(let value):
            providers = value.providers
            selectedID = value.selected ?? value.providers.first?.id
            mcpURL = value.mcp
            configLoadBlocked = false
        case .unreadable:
            configLoadBlocked = true
        case .missing, .corrupt:
            configLoadBlocked = false
        }

        switch readProtectedJSON([LocalSessionGroup].self, from: groupsURL) {
        case .loaded(let value):
            groups = value
            groupsLoadBlocked = false
        case .unreadable:
            groupsLoadBlocked = true
        case .missing, .corrupt:
            groupsLoadBlocked = false
        }

        switch readProtectedJSON([LocalSession].self, from: historyURL) {
        case .loaded(let value):
            sessions = value
            historyLoadBlocked = false
        case .unreadable:
            // Existing sessions.json is locked (e.g. background prewarm). Keep
            // writes disabled until protected data becomes available.
            historyLoadBlocked = true
        case .corrupt:
            quarantineCorruptFile(at: historyURL)
            if case .loaded(let recovered) = readProtectedJSON([LocalSession].self, from: backupHistoryURL),
               !recovered.isEmpty {
                sessions = recovered
                historyLoadBlocked = false
                persist()
            } else {
                historyLoadBlocked = false
            }
        case .missing:
            historyLoadBlocked = false
            if case .loaded(let recovered) = readProtectedJSON([LocalSession].self, from: backupHistoryURL),
               !recovered.isEmpty {
                sessions = recovered
                persist()
            } else if case .loaded(let legacy) = readProtectedJSON([LocalMessage].self, from: legacyHistoryURL),
                      !legacy.isEmpty {
                let title = String(legacy.first(where: { $0.role == .user })?.text.prefix(30) ?? "")
                sessions = [LocalSession(title: title, messages: legacy)]
                try? FileManager.default.removeItem(at: legacyHistoryURL)
                persist()
            }
        }

        if !groupsLoadBlocked {
            let validGroups = Set(groups.map(\.id))
            for index in sessions.indices where sessions[index].groupID != nil && !validGroups.contains(sessions[index].groupID!) {
                sessions[index].groupID = nil
            }
        }

        // Never overwrite sessions.json during startup: keep an in-memory empty
        // draft session until the user explicitly sends a message or edits it.
        if sessions.isEmpty {
            let draftSession = LocalSession()
            sessions = [draftSession]
            currentID = draftSession.id
        } else if currentID == nil || !sessions.contains(where: { $0.id == currentID }) {
            currentID = sessions.first?.id
        }
    }

    private func persist() {
        guard !historyLoadBlocked else { return }
        guard let data = try? JSONEncoder().encode(sessions) else { return }
        let directory = historyURL.deletingLastPathComponent()
        try? FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        if let existing = try? Data(contentsOf: historyURL), !existing.isEmpty, existing != data,
           let decoded = try? JSONDecoder().decode([LocalSession].self, from: existing),
           decoded.contains(where: { !$0.messages.isEmpty }) {
            try? existing.write(to: backupHistoryURL, options: Self.writeOptions)
        }
        try? data.write(to: historyURL, options: Self.writeOptions)
    }

    private func persistGroups() {
        guard !groupsLoadBlocked else { return }
        guard let data = try? JSONEncoder().encode(groups) else { return }
        try? FileManager.default.createDirectory(at: groupsURL.deletingLastPathComponent(),
                                                 withIntermediateDirectories: true)
        try? data.write(to: groupsURL, options: Self.writeOptions)
    }

    func newSession(in groupID: UUID? = nil) {
        stop()
        let resolvedGroup = groupID.flatMap { id in groups.contains(where: { $0.id == id }) ? id : nil }
        let session = LocalSession(groupID: resolvedGroup)
        sessions.insert(session, at: 0)
        currentID = session.id
        persist()
    }

    func selectSession(_ id: UUID) {
        guard sessions.contains(where: { $0.id == id }) else { return }
        stop()
        currentID = id
        persist()
    }

    func renameSession(_ id: UUID, title: String) {
        guard let index = sessions.firstIndex(where: { $0.id == id }) else { return }
        sessions[index].title = title.trimmingCharacters(in: .whitespacesAndNewlines)
        persist()
    }

    func deleteSession(_ id: UUID) {
        sessions.removeAll { $0.id == id }
        if currentID == id { currentID = sessions.first?.id }
        if sessions.isEmpty { newSession() }
        persist()
    }

    @discardableResult
    func createGroup(name: String) -> LocalSessionGroup? {
        let trimmed = name.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return nil }
        if let existing = groups.first(where: { $0.name.compare(trimmed, options: .caseInsensitive) == .orderedSame }) {
            return existing
        }
        let group = LocalSessionGroup(name: trimmed)
        groups.append(group)
        persistGroups()
        return group
    }

    func renameGroup(_ id: UUID, name: String) {
        let trimmed = name.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty, let index = groups.firstIndex(where: { $0.id == id }) else { return }
        groups[index].name = trimmed
        persistGroups()
    }

    func deleteGroup(_ id: UUID) {
        groups.removeAll { $0.id == id }
        for index in sessions.indices where sessions[index].groupID == id {
            sessions[index].groupID = nil
        }
        persistGroups()
        persist()
    }

    func moveSession(_ id: UUID, to groupID: UUID?) {
        guard let index = sessions.firstIndex(where: { $0.id == id }) else { return }
        if let groupID, !groups.contains(where: { $0.id == groupID }) { return }
        sessions[index].groupID = groupID
        persist()
    }

    func clear() {
        stop()
        messages = []
        if let index = sessions.firstIndex(where: { $0.id == currentID }) { sessions[index].title = "" }
        persist()
    }

    // MARK: turn

    func send(_ text: String, images: [UIImage] = []) {
        let prompt = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard (!prompt.isEmpty || !images.isEmpty), !busy, ready else { return }
        error = nil
        let encoded = images.prefix(4).compactMap(Self.jpeg)
        let title = prompt.isEmpty ? "（图片）" : prompt
        messages.append(LocalMessage(role: .user, text: prompt.isEmpty ? title : prompt, images: encoded))
        persist()
        busy = true
        task = Task { [weak self] in
            await self?.run()
            self?.busy = false
        }
    }

    /// Drops the tail of the current Session (the answer and its tool traffic)
    /// and runs the last prompt again.
    func retryLast() {
        guard !busy, ready, let index = sessions.firstIndex(where: { $0.id == currentID }) else { return }
        var list = sessions[index].messages
        while let last = list.last, last.role == .assistant || last.role == .tool { list.removeLast() }
        guard list.contains(where: { $0.role == .user }) else { return }
        sessions[index].messages = list
        persist()
        error = nil
        busy = true
        task = Task { [weak self] in
            await self?.run()
            self?.busy = false
        }
    }

    /// Rewinds the current Session to just before `messageID` and reports the
    /// text to put back in the composer, so the user edits instead of retyping.
    func rewind(before messageID: UUID) -> String? {
        guard !busy, let index = sessions.firstIndex(where: { $0.id == currentID }),
              let position = sessions[index].messages.firstIndex(where: { $0.id == messageID })
        else { return nil }
        let text = sessions[index].messages[position].text
        sessions[index].messages.removeSubrange(position...)
        persist()
        return text
    }

    func stop() {
        decision?.resume(returning: false)
        decision = nil
        approval = nil
        questionContinuation?.resume(returning: "用户取消了当前任务。")
        questionContinuation = nil
        pendingQuestion = nil
        task?.cancel()
        busy = false
    }

    /// Answer the pending approval. Denying reports back to the model as a tool
    /// failure instead of silently skipping the call.
    func resolve(_ approved: Bool) {
        approval = nil
        decision?.resume(returning: approved)
        decision = nil
    }

    /// Submit or skip an interactive `ask_question` prompt raised by the local model.
    func resolveQuestion(answers: [[String]], rejected: Bool) {
        let request = pendingQuestion
        pendingQuestion = nil
        let formatted: String
        if rejected {
            formatted = "用户跳过了该提问。"
        } else if let request {
            let lines = request.questions.enumerated().map { index, item -> String in
                let picked = (index < answers.count ? answers[index] : [])
                    .map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }
                    .filter { !$0.isEmpty }
                let answerText = picked.isEmpty ? "（未选择）" : picked.joined(separator: "、")
                return "Q\(index + 1): \(item.question)\nA\(index + 1): \(answerText)"
            }
            formatted = lines.joined(separator: "\n\n")
        } else {
            formatted = "用户已回复提问。"
        }
        questionContinuation?.resume(returning: formatted)
        questionContinuation = nil
    }

    private func allowed(_ call: ToolCall) async -> Bool {
        if autoAllowTools { return true }
        // Reading the workspace or asking the user a structured question needs no approval gate.
        if call.name == "list_files" || call.name == "read_file" || call.name == "ask_question" { return true }
        approval = LocalApproval(tool: call.name, detail: call.arguments)
        return await withCheckedContinuation { continuation in
            decision = continuation
        }
    }

    private func beginBackgroundRun() {
        guard backgroundTaskID == .invalid else { return }
        backgroundTaskID = UIApplication.shared.beginBackgroundTask(withName: "miao.local.turn") { [weak self] in
            Task { @MainActor [weak self] in
                self?.endBackgroundRun()
            }
        }
    }

    private func endBackgroundRun() {
        guard backgroundTaskID != .invalid else { return }
        let id = backgroundTaskID
        backgroundTaskID = .invalid
        UIApplication.shared.endBackgroundTask(id)
    }

    private func run() async {
        beginBackgroundRun()
        defer { endBackgroundRun() }
        var turnWrittenFiles: [String] = []
        // The loop is bounded so a model that keeps asking for tools cannot spin forever.
        for _ in 0..<12 {
            if Task.isCancelled { return }
            do {
                let reply = try await complete()
                if !reply.tools.isEmpty {
                    for call in reply.tools {
                        if Task.isCancelled { return }
                        if let written = try await perform(call), !turnWrittenFiles.contains(written) {
                            turnWrittenFiles.append(written)
                        }
                    }
                } else {
                    // Streaming already grew the bubble; only a quiet reply needs one.
                    if reply.streamed {
                        if !turnWrittenFiles.isEmpty, let lastIndex = messages.indices.last, messages[lastIndex].role == .assistant {
                            messages[lastIndex].files = turnWrittenFiles
                        }
                    } else {
                        messages.append(LocalMessage(role: .assistant, text: reply.text, files: turnWrittenFiles))
                    }
                    persist()
                    return
                }
            } catch {
                self.error = message(error)
                return
            }
        }
        messages.append(LocalMessage(role: .assistant, text: "（工具调用次数达到上限，先停在这里）", files: turnWrittenFiles))
        persist()
    }

    private struct ToolCall { let id: String; let name: String; let arguments: String }
    private struct Reply { let text: String; let tools: [ToolCall]; let streamed: Bool }

    /// Streams the provider response so text appears as it arrives, and folds
    /// indexed tool-call deltas back into ordered calls. `stream: true` is the
    /// only change to the request body; the wire format stays OpenAI's chat completions.
    private func complete() async throws -> Reply {
        var request = URLRequest(url: try endpoint())
        request.httpMethod = "POST"
        request.setValue("application/json", forHTTPHeaderField: "content-type")
        request.setValue("Bearer \(provider.apiKey)", forHTTPHeaderField: "authorization")
        request.timeoutInterval = 120
        request.httpBody = try JSONSerialization.data(withJSONObject: [
            "model": provider.model,
            "messages": wireMessages(),
            "tools": toolDefinitions(),
            "stream": true,
        ])
        let (bytes, response) = try await URLSession.shared.bytes(for: request)
        guard let status = (response as? HTTPURLResponse)?.statusCode else { throw LocalAgentError.badResponse }
        guard (200..<300).contains(status) else {
            let body = try await bytes.reduce(into: Data()) { $0.append($1) }
            throw LocalAgentError.provider(status, String(decoding: body.prefix(400), as: UTF8.self))
        }

        var text = ""
        var builders: [Int: (id: String?, name: String, arguments: String)] = [:]
        var streamed = false

        for try await line in bytes.lines {
            guard line.hasPrefix("data:") else { continue }
            let payload = line.dropFirst(5).trimmingCharacters(in: .whitespaces)
            if payload == "[DONE]" { break }
            guard let object = try? JSONSerialization.jsonObject(with: Data(payload.utf8)) as? [String: Any],
                  let choices = object["choices"] as? [[String: Any]],
                  let first = choices.first,
                  let delta = first["delta"] as? [String: Any]
            else { continue }

            if let piece = delta["content"] as? String, !piece.isEmpty {
                text += piece
                if streamed { messages[messages.count - 1].text = text }
                else { messages.append(LocalMessage(role: .assistant, text: text)); streamed = true }
            }
            if let calls = delta["tool_calls"] as? [[String: Any]] {
                for call in calls {
                    let index = call["index"] as? Int ?? 0
                    var entry = builders[index] ?? (id: nil, name: "", arguments: "")
                    if let id = call["id"] as? String, !id.isEmpty { entry.id = id }
                    if let function = call["function"] as? [String: Any] {
                        if let name = function["name"] as? String, !name.isEmpty {
                            if entry.name.isEmpty { entry.name = name }
                            else if name != entry.name { entry.name += name }
                        }
                        if let arguments = function["arguments"] as? String { entry.arguments += arguments }
                    }
                    builders[index] = entry
                }
            }
            if Task.isCancelled { break }
        }

        let tools: [ToolCall] = builders.keys.sorted().compactMap { index in
            guard let entry = builders[index], !entry.name.isEmpty else { return nil }
            let trimmedArgs = entry.arguments.trimmingCharacters(in: .whitespacesAndNewlines)
            return ToolCall(
                id: entry.id ?? UUID().uuidString,
                name: entry.name,
                arguments: trimmedArgs.isEmpty ? "{}" : trimmedArgs
            )
        }
        if !tools.isEmpty, text.isEmpty, streamed {
            // A turn that only calls a tool must not leave an empty bubble behind.
            messages.removeLast()
            streamed = false
        }
        if !tools.isEmpty {
            return Reply(text: text, tools: tools, streamed: streamed)
        }
        return Reply(text: text.isEmpty ? "（模型没有返回内容）" : text, tools: [], streamed: streamed)
    }

    /// Phone photos are far larger than a model needs; shrink once, then keep
    /// the small copy so a Session file stays reasonable.
    static func jpeg(_ image: UIImage) -> String? {
        let maxEdge: CGFloat = 1024
        let pixelWidth = image.size.width * image.scale
        let pixelHeight = image.size.height * image.scale
        let longest = max(pixelWidth, pixelHeight)
        guard longest > 0 else { return nil }
        let scale = min(1, maxEdge / longest)
        let size = CGSize(width: max(1, (pixelWidth * scale).rounded()),
                          height: max(1, (pixelHeight * scale).rounded()))
        let format = UIGraphicsImageRendererFormat()
        format.scale = 1
        let renderer = UIGraphicsImageRenderer(size: size, format: format)
        let small = renderer.image { _ in image.draw(in: CGRect(origin: .zero, size: size)) }
        return small.jpegData(compressionQuality: 0.7)?.base64EncodedString()
    }

    private func endpoint() throws -> URL {
        let trimmed = provider.baseURL.trimmingCharacters(in: .whitespacesAndNewlines)
        guard var url = URL(string: trimmed) else { throw LocalAgentError.badEndpoint }
        if !url.path.hasSuffix("/chat/completions") { url.appendPathComponent("chat/completions") }
        return url
    }

    private func wireMessages() -> [[String: Any]] {
        let formatter = DateFormatter()
        formatter.locale = Locale(identifier: "zh_CN")
        formatter.dateFormat = "yyyy-MM-dd HH:mm (EEEE)"
        let now = "\(formatter.string(from: Date())) [\(TimeZone.current.identifier)]"
        var wire: [[String: Any]] = [[
            "role": "system",
            "content": """
            You are miao running inside the user's phone. Current local time: \(now). \
            You can search the internet with web_search for news and real-time information, fetch a \
            specific webpage with fetch_url, read, list and write files in your workspace, and call \
            ask_question when you want the user to pick among options or clarify requirements via an \
            interactive popup card. Paths are relative to the workspace (for example `hello.md` or \
            `notes/summary.md`). Whenever the user asks you to create, write, or export a file, \
            ALWAYS call write_file so the app can render a preview and download card below your reply. \
            Be concise. When you change a file, say which file you changed.
            """,
        ]]
        for message in messages {
            switch message.role {
            case .user:
                if message.images.isEmpty {
                    wire.append(["role": "user", "content": message.text])
                } else {
                    var parts: [[String: Any]] = [["type": "text", "text": message.text]]
                    for image in message.images {
                        parts.append(["type": "image_url",
                                      "image_url": ["url": "data:image/jpeg;base64,\(image)"]])
                    }
                    wire.append(["role": "user", "content": parts])
                }
            case .assistant: wire.append(["role": "assistant", "content": message.text])
            case .tool:
                wire.append(["role": "user", "content": "[\(message.toolName ?? "tool")] \(message.text)"])
            }
        }
        return wire
    }

    // MARK: tools

    private static let tools: [[String: Any]] = [
        tool("web_search", "Search the web for up-to-date news, facts, and real-time information. Returns titles, URLs, and snippets.", ["query": "string"]),
        tool("fetch_url", "Fetch an HTTP(S) URL and return its readable text content", ["url": "string"]),
        tool("list_files", "List files under a workspace directory", ["path": "string"]),
        tool("read_file", "Read a UTF-8 text file from the workspace", ["path": "string"]),
        tool("write_file", "Write a UTF-8 text file in the workspace", ["path": "string", "content": "string"]),
        [
            "type": "function",
            "function": [
                "name": "ask_question",
                "description": "Ask the user one or more structured questions with selectable options in a native popup card when clarifying preferences or choices.",
                "parameters": [
                    "type": "object",
                    "properties": [
                        "questions": [
                            "type": "array",
                            "items": [
                                "type": "object",
                                "properties": [
                                    "question": ["type": "string", "description": "The question to display"],
                                    "header": ["type": "string", "description": "Optional short tag"],
                                    "options": [
                                        "type": "array",
                                        "items": ["type": "string"],
                                        "description": "Selectable answer choices",
                                    ],
                                    "multiSelect": ["type": "boolean", "description": "Allow selecting multiple options"],
                                    "custom": ["type": "boolean", "description": "Allow custom free-text input (default true)"],
                                ],
                                "required": ["question", "options"],
                            ],
                        ],
                    ],
                    "required": ["questions"],
                ],
            ],
        ],
    ]

    /// Built-in tools plus whatever the configured MCP server advertises.
    private func toolDefinitions() -> [[String: Any]] {
        Self.tools + mcpTools.compactMap { tool in
            guard let data = try? JSONEncoder().encode(tool.inputSchema),
                  let schema = try? JSONSerialization.jsonObject(with: data) as? [String: Any]
            else { return nil }
            return ["type": "function",
                    "function": ["name": tool.name,
                                 "description": tool.description ?? "",
                                 "parameters": schema]]
        }
    }

    private func callMCP(_ call: ToolCall) async throws -> String {
        guard let client = mcpClient else { return "MCP 未连接" }
        let decoded = try? JSONDecoder().decode(Value.self, from: Data(call.arguments.utf8))
        guard case .object(let arguments)? = decoded else { throw LocalAgentError.badResponse }
        let (content, isError) = try await client.callTool(name: call.name, arguments: arguments)
        let text = content.compactMap { item -> String? in
            if case .text(let value, _, _) = item { return value }
            return nil
        }.joined(separator: "\n")
        if isError == true { return "失败：\(text)" }
        return text.isEmpty ? "（无文本返回）" : text
    }

    private static func tool(_ name: String, _ description: String, _ properties: [String: String]) -> [String: Any] {
        [
            "type": "function",
            "function": [
                "name": name,
                "description": description,
                "parameters": [
                    "type": "object",
                    "properties": properties.mapValues { ["type": $0] },
                    "required": Array(properties.keys),
                ],
            ],
        ]
    }

    @discardableResult
    private func perform(_ call: ToolCall) async throws -> String? {
        let arguments = (try? JSONSerialization.jsonObject(with: Data(call.arguments.utf8))) as? [String: Any] ?? [:]
        let summary: String
        if call.name == "web_search", let query = arguments["query"] as? String, !query.isEmpty {
            summary = "调用 web_search：\(query)"
        } else if call.name == "fetch_url", let url = arguments["url"] as? String, !url.isEmpty {
            summary = "调用 fetch_url：\(url)"
        } else if call.name == "write_file", let path = arguments["path"] as? String, !path.isEmpty {
            summary = "写入文件：\(path)"
        } else if call.name == "ask_question" {
            summary = "等待你回答提问"
        } else {
            summary = "调用 \(call.name)"
        }
        messages.append(LocalMessage(role: .tool, text: summary, toolName: call.name))
        persist()
        let result: String
        var writtenPath: String?
        do {
            if !(await allowed(call)) {
                result = "用户拒绝了这次操作。"
                messages.append(LocalMessage(role: .tool, text: result, toolName: call.name))
                persist()
                return nil
            }
            if mcpTools.contains(where: { $0.name == call.name }) {
                result = try await callMCP(call)
            } else {
                switch call.name {
                case "web_search": result = try await webSearch(arguments["query"] as? String ?? "")
                case "list_files": result = try list(arguments["path"] as? String ?? ".")
                case "read_file": result = try read(arguments["path"] as? String ?? "")
                case "write_file":
                    let outcome = try write(arguments["path"] as? String ?? "",
                                            arguments["content"] as? String ?? "")
                    result = outcome.summary
                    writtenPath = outcome.relativePath
                case "fetch_url": result = try await fetch(arguments["url"] as? String ?? "")
                case "ask_question": result = await askUserQuestion(arguments)
                default: result = "未知工具：\(call.name)"
                }
            }
        } catch {
            result = "失败：\(message(error))"
        }
        messages.append(LocalMessage(role: .tool, text: result, toolName: call.name))
        persist()
        return writtenPath
    }

    private func askUserQuestion(_ arguments: [String: Any]) async -> String {
        var rawItems: [[String: Any]] = []
        if let list = arguments["questions"] as? [[String: Any]] {
            rawItems = list
        } else if let encoded = arguments["questions"] as? String,
                  let data = encoded.data(using: .utf8),
                  let decoded = try? JSONSerialization.jsonObject(with: data) as? [[String: Any]] {
            rawItems = decoded
        } else if arguments["question"] is String {
            rawItems = [arguments]
        }

        let items: [QuestionPromptItem] = rawItems.enumerated().compactMap { index, entry in
            let question = (entry["question"] as? String ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
            guard !question.isEmpty else { return nil }
            let header = (entry["header"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines)
            let multiSelect = (entry["multiSelect"] as? Bool) ?? (entry["is_multi_select"] as? Bool) ?? false
            let custom = (entry["custom"] as? Bool) ?? true
            var options: [QuestionPromptOption] = []
            if let stringOpts = entry["options"] as? [String] {
                options = stringOpts.compactMap { raw in
                    let label = raw.trimmingCharacters(in: .whitespacesAndNewlines)
                    return label.isEmpty ? nil : QuestionPromptOption(label: label)
                }
            } else if let objOpts = entry["options"] as? [[String: Any]] {
                options = objOpts.compactMap { opt in
                    let label = (opt["label"] as? String ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
                    guard !label.isEmpty else { return nil }
                    let desc = (opt["description"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines)
                    return QuestionPromptOption(label: label, description: desc?.isEmpty == true ? nil : desc)
                }
            }
            return QuestionPromptItem(
                id: "local_q_\(index)_\(question.hashValue)",
                question: question,
                header: header?.isEmpty == true ? nil : header,
                options: options,
                multiSelect: multiSelect,
                custom: custom
            )
        }

        guard !items.isEmpty else {
            return "提问参数缺少有效的问题内容。"
        }

        questionContinuation?.resume(returning: "提问已被新的提问替换。")
        questionContinuation = nil
        pendingQuestion = QuestionPromptRequest(id: UUID().uuidString, questions: items)
        return await withCheckedContinuation { continuation in
            questionContinuation = continuation
        }
    }

    private func normalizedRelativePath(_ rawPath: String) -> String {
        var cleaned = rawPath.trimmingCharacters(in: .whitespacesAndNewlines)
        if cleaned.hasPrefix("file://"), let url = URL(string: cleaned) {
            cleaned = url.path
        }
        let base = workspace.standardizedFileURL.path
        if cleaned.hasPrefix(base + "/") {
            cleaned = String(cleaned.dropFirst(base.count + 1))
        }
        while cleaned.hasPrefix("~/") { cleaned = String(cleaned.dropFirst(2)) }
        while cleaned.hasPrefix("./") { cleaned = String(cleaned.dropFirst(2)) }
        while cleaned.hasPrefix("/") { cleaned = String(cleaned.dropFirst()) }
        return cleaned
    }

    private func resolve(_ path: String) throws -> URL {
        let relative = normalizedRelativePath(path)
        let candidate = relative.isEmpty ? workspace : workspace.appendingPathComponent(relative)
        // Symlinks and `..` must not escape the workspace.
        let base = workspace.standardizedFileURL.path
        let target = candidate.standardizedFileURL.path
        guard target == base || target.hasPrefix(base + "/") else { throw LocalAgentError.outsideWorkspace }
        return URL(fileURLWithPath: target)
    }

    private func list(_ path: String) throws -> String {
        let url = try resolve(path)
        let entries = try FileManager.default.contentsOfDirectory(atPath: url.path).sorted()
        return entries.isEmpty ? "（空目录）" : entries.joined(separator: "\n")
    }

    private func read(_ path: String) throws -> String {
        let data = try Data(contentsOf: try resolve(path))
        let text = String(decoding: data.prefix(200_000), as: UTF8.self)
        return text.isEmpty ? "（空文件）" : text
    }

    private func write(_ path: String, _ content: String) throws -> (summary: String, relativePath: String) {
        let relative = normalizedRelativePath(path)
        guard !relative.isEmpty else { throw LocalAgentError.outsideWorkspace }
        let url = try resolve(relative)
        try FileManager.default.createDirectory(at: url.deletingLastPathComponent(),
                                                withIntermediateDirectories: true)
        try Data(content.utf8).write(to: url, options: Self.writeOptions)
        let base = workspace.standardizedFileURL.path
        let resolvedRelative: String
        if url.path.hasPrefix(base + "/") {
            resolvedRelative = String(url.path.dropFirst(base.count + 1))
        } else {
            resolvedRelative = url.lastPathComponent
        }
        return (
            summary: "已写入 \(resolvedRelative)（\(content.utf8.count) 字节）",
            relativePath: resolvedRelative
        )
    }

    func localDownloadedFile(for relativePath: String) -> RemoteDownloadedFile? {
        guard let url = try? resolve(relativePath) else { return nil }
        var isDir: ObjCBool = false
        guard FileManager.default.fileExists(atPath: url.path, isDirectory: &isDir), !isDir.boolValue else {
            return nil
        }
        let attrs = try? FileManager.default.attributesOfItem(atPath: url.path)
        let size = (attrs?[.size] as? Int64) ?? 0
        return RemoteDownloadedFile(
            remotePath: url.path,
            localURL: url,
            name: url.lastPathComponent,
            size: max(0, size),
            mimeType: Self.inferLocalMimeType(for: url.pathExtension)
        )
    }

    /// Resolves files written during the assistant message's turn, including legacy
    /// sessions saved before `LocalMessage.files` was persisted directly.
    func generatedFiles(for message: LocalMessage) -> [RemoteDownloadedFile] {
        guard message.role == .assistant else { return [] }
        var candidatePaths = message.files
        if candidatePaths.isEmpty, let msgIndex = messages.firstIndex(where: { $0.id == message.id }) {
            var idx = msgIndex - 1
            var legacyPaths: [String] = []
            while idx >= 0 {
                let prev = messages[idx]
                if prev.role == .user { break }
                if prev.role == .tool, prev.toolName == "write_file" {
                    if prev.text.hasPrefix("已写入 "),
                       let endRange = prev.text.range(of: "（") {
                        let name = String(prev.text[prev.text.index(prev.text.startIndex, offsetBy: 4)..<endRange.lowerBound])
                            .trimmingCharacters(in: .whitespacesAndNewlines)
                        if !name.isEmpty, !legacyPaths.contains(name) {
                            legacyPaths.insert(name, at: 0)
                        }
                    }
                }
                idx -= 1
            }
            candidatePaths = legacyPaths
        }
        var seen = Set<String>()
        return candidatePaths.compactMap { rel in
            guard let file = localDownloadedFile(for: rel), seen.insert(file.localURL.path).inserted else {
                return nil
            }
            return file
        }
    }

    private static func inferLocalMimeType(for ext: String) -> String {
        switch ext.lowercased() {
        case "md", "markdown": return "text/markdown; charset=utf-8"
        case "txt", "log": return "text/plain; charset=utf-8"
        case "json": return "application/json; charset=utf-8"
        case "html", "htm": return "text/html; charset=utf-8"
        case "css": return "text/css; charset=utf-8"
        case "csv": return "text/csv; charset=utf-8"
        case "xml": return "application/xml; charset=utf-8"
        case "yaml", "yml": return "text/yaml; charset=utf-8"
        case "pdf": return "application/pdf"
        case "png": return "image/png"
        case "jpg", "jpeg": return "image/jpeg"
        case "webp": return "image/webp"
        case "gif": return "image/gif"
        case "heic": return "image/heic"
        case "svg": return "image/svg+xml"
        case "mp4": return "video/mp4"
        case "mov": return "video/quicktime"
        case "mp3": return "audio/mpeg"
        case "wav": return "audio/wav"
        case "zip": return "application/zip"
        default: return "text/plain; charset=utf-8"
        }
    }

    private static let browserUserAgent = "Mozilla/5.0 (iPhone; CPU iPhone OS 18_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.0 Mobile/15E148 Safari/604.1"

    private static func browserRequest(url: URL) -> URLRequest {
        var request = URLRequest(url: url)
        request.timeoutInterval = 30
        request.setValue(browserUserAgent, forHTTPHeaderField: "User-Agent")
        request.setValue("zh-CN,zh;q=0.9,en;q=0.8", forHTTPHeaderField: "Accept-Language")
        return request
    }

    private static func parseHTTPURL(_ raw: String) throws -> URL {
        var cleaned = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        if (cleaned.hasPrefix("<") && cleaned.hasSuffix(">"))
            || (cleaned.hasPrefix("\"") && cleaned.hasSuffix("\""))
            || (cleaned.hasPrefix("'") && cleaned.hasSuffix("'")) {
            cleaned = String(cleaned.dropFirst().dropLast()).trimmingCharacters(in: .whitespacesAndNewlines)
        }
        guard !cleaned.isEmpty else { throw LocalAgentError.badEndpoint }
        if !cleaned.contains("://"), cleaned.contains(".") {
            cleaned = "https://\(cleaned)"
        }
        let parsed = URL(string: cleaned) ?? URL(string: cleaned, encodingInvalidCharacters: true)
        guard let url = parsed,
              let scheme = url.scheme?.lowercased(),
              (scheme == "https" || scheme == "http"),
              let host = url.host, !host.isEmpty
        else { throw LocalAgentError.badEndpoint }
        return url
    }

    private static func encodeQuery(_ value: String) -> String {
        var allowed = CharacterSet.urlQueryAllowed
        allowed.remove(charactersIn: "&+=?#")
        return value.addingPercentEncoding(withAllowedCharacters: allowed) ?? value
    }

    private static func decodeText(_ data: Data) -> String {
        if let utf8 = String(data: data, encoding: .utf8) { return utf8 }
        var converted: NSString?
        _ = NSString.stringEncoding(for: data, encodingOptions: nil, convertedString: &converted, usedLossyConversion: nil)
        if let converted { return converted as String }
        return String(decoding: data, as: UTF8.self)
    }

    private static func stripHTML(_ html: String) -> String {
        var text = html
        let blockPatterns = [
            "<script[\\s\\S]*?</script>",
            "<style[\\s\\S]*?</style>",
            "<noscript[\\s\\S]*?</noscript>",
            "<svg[\\s\\S]*?</svg>",
            "<!--[\\s\\S]*?-->",
        ]
        for pattern in blockPatterns {
            if let regex = try? NSRegularExpression(pattern: pattern, options: [.caseInsensitive]) {
                let range = NSRange(text.startIndex..<text.endIndex, in: text)
                text = regex.stringByReplacingMatches(in: text, range: range, withTemplate: " ")
            }
        }
        if let brRegex = try? NSRegularExpression(pattern: "<(?:br|/p|/div|/li|/h[1-6]|/tr)[^>]*>", options: [.caseInsensitive]) {
            let range = NSRange(text.startIndex..<text.endIndex, in: text)
            text = brRegex.stringByReplacingMatches(in: text, range: range, withTemplate: "\n")
        }
        if let tagRegex = try? NSRegularExpression(pattern: "<[^>]+>", options: []) {
            let range = NSRange(text.startIndex..<text.endIndex, in: text)
            text = tagRegex.stringByReplacingMatches(in: text, range: range, withTemplate: " ")
        }
        text = decodeHTMLEntities(text)
        let lines = text
            .components(separatedBy: .newlines)
            .map { $0.replacingOccurrences(of: "\\s+", with: " ", options: .regularExpression).trimmingCharacters(in: .whitespaces) }
            .filter { !$0.isEmpty }
        return lines.joined(separator: "\n")
    }

    private static func decodeHTMLEntities(_ value: String) -> String {
        value
            .replacingOccurrences(of: "&nbsp;", with: " ")
            .replacingOccurrences(of: "&amp;", with: "&")
            .replacingOccurrences(of: "&lt;", with: "<")
            .replacingOccurrences(of: "&gt;", with: ">")
            .replacingOccurrences(of: "&quot;", with: "\"")
            .replacingOccurrences(of: "&#39;", with: "'")
            .replacingOccurrences(of: "&#x27;", with: "'")
            .replacingOccurrences(of: "&ldquo;", with: "“")
            .replacingOccurrences(of: "&rdquo;", with: "”")
    }

    private static func extractBingResults(from html: String) -> [String] {
        guard let itemRegex = try? NSRegularExpression(pattern: "<li class=\"b_algo\"[\\s\\S]*?</li>", options: [.caseInsensitive]),
              let hrefRegex = try? NSRegularExpression(pattern: "href=\"(https?://[^\"]+)\"", options: [.caseInsensitive])
        else { return [] }
        let fullRange = NSRange(html.startIndex..<html.endIndex, in: html)
        let matches = itemRegex.matches(in: html, range: fullRange)
        var results: [String] = []
        for match in matches.prefix(8) {
            guard let blockRange = Range(match.range, in: html) else { continue }
            let block = String(html[blockRange])
            let blockNSRange = NSRange(block.startIndex..<block.endIndex, in: block)
            let link: String?
            if let hrefMatch = hrefRegex.firstMatch(in: block, range: blockNSRange),
               let urlRange = Range(hrefMatch.range(at: 1), in: block) {
                link = decodeHTMLEntities(String(block[urlRange]))
            } else {
                link = nil
            }
            let summary = stripHTML(block)
                .replacingOccurrences(of: "\n", with: " ")
                .trimmingCharacters(in: .whitespacesAndNewlines)
            guard !summary.isEmpty else { continue }
            let entry = link.map { "\(summary)\nURL: \($0)" } ?? summary
            results.append("\(results.count + 1). \(entry)")
        }
        return results
    }

    private func webSearch(_ rawQuery: String) async throws -> String {
        let query = rawQuery.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !query.isEmpty else { throw LocalAgentError.badEndpoint }
        let encoded = Self.encodeQuery(query)
        let endpoints = [
            "https://cn.bing.com/search?q=\(encoded)&setlang=zh-Hans&mkt=zh-CN",
            "https://www.bing.com/search?q=\(encoded)&setlang=zh-Hans",
            "https://html.duckduckgo.com/html/?q=\(encoded)",
        ]
        var lastError: Error?
        for endpoint in endpoints {
            guard let url = URL(string: endpoint) else { continue }
            do {
                let (data, response) = try await URLSession.shared.data(for: Self.browserRequest(url: url))
                let status = (response as? HTTPURLResponse)?.statusCode ?? 0
                guard (200..<300).contains(status), !data.isEmpty else { continue }
                let html = Self.decodeText(data.prefix(350_000))
                let structured = Self.extractBingResults(from: html)
                if !structured.isEmpty {
                    return "搜索结果（\(query)）：\n\n" + structured.joined(separator: "\n\n")
                }
                let plain = Self.stripHTML(html)
                if !plain.isEmpty {
                    return "搜索结果（\(query)）：\n\n\(String(plain.prefix(12_000)))"
                }
            } catch {
                lastError = error
            }
        }
        if let lastError { throw lastError }
        return "未找到与「\(query)」相关的搜索结果"
    }

    private func fetch(_ value: String) async throws -> String {
        let url = try Self.parseHTTPURL(value)
        let (data, response) = try await URLSession.shared.data(for: Self.browserRequest(url: url))
        let http = response as? HTTPURLResponse
        let status = http?.statusCode ?? 0
        let contentType = http?.value(forHTTPHeaderField: "Content-Type")?.lowercased() ?? ""
        let raw = Self.decodeText(data.prefix(300_000))
        let looksHTML = contentType.contains("html")
            || raw.prefix(256).lowercased().contains("<html")
            || raw.prefix(256).lowercased().contains("<!doctype")
        let body = looksHTML ? Self.stripHTML(raw) : raw
        return "HTTP \(status)\n\(String(body.prefix(20_000)))"
    }

    private func message(_ error: Error) -> String {
        if let value = error as? LocalAgentError { return value.text }
        return error.localizedDescription
    }
}

enum LocalAgentError: Error {
    case badEndpoint, badResponse, outsideWorkspace
    case provider(Int, String)

    var text: String {
        switch self {
        case .badEndpoint: return "接口地址无效"
        case .badResponse: return "模型返回了无法解析的内容"
        case .outsideWorkspace: return "路径超出了本机工作区"
        case .provider(let status, let body): return "服务商返回 \(status)：\(body)"
        }
    }
}

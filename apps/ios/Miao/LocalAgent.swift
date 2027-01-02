import AVFoundation
import ActivityKit
import BackgroundTasks
import Compression
import CryptoKit
import Foundation
import MCP
import MiaoCore
import PDFKit
import UIKit
import UniformTypeIdentifiers
import Vision
import WebKit
import Observation

/// On-device assistant: it talks to a provider the owner configured on the phone
/// and runs its tools against the app's own sandbox. Nothing here needs a
/// computer, an account, or the relay.
struct LocalProvider: Codable, Sendable, Equatable, Identifiable {
    enum AuthKind: String, Codable, Sendable, Hashable {
        case apiKey
        case githubCopilotOAuth
        case openaiOAuth
        case commandCodeOAuth
    }

    var id = UUID()
    var name: String = ""
    var baseURL: String = ""
    var apiKey: String = ""
    var model: String = ""
    var authKind: AuthKind = .apiKey
    var oauthRefreshToken: String = ""
    var oauthExpiresAt: Double = 0
    var oauthAccountID: String = ""
    var oauthProjectID: String = ""
    var availableModels: [String] = []
    var modelNames: [String: String] = [:]
    var reasoningEffort: String = ""
    var serviceTier: String = ""
    var modelReasoningEfforts: [String: [String]] = [:]

    var isOAuth: Bool { authKind != .apiKey }

    init(
        id: UUID = UUID(),
        name: String = "",
        baseURL: String = "",
        apiKey: String = "",
        model: String = "",
        authKind: AuthKind = .apiKey,
        oauthRefreshToken: String = "",
        oauthExpiresAt: Double = 0,
        oauthAccountID: String = "",
        oauthProjectID: String = "",
        availableModels: [String] = [],
        modelNames: [String: String] = [:],
        reasoningEffort: String = "",
        serviceTier: String = "",
        modelReasoningEfforts: [String: [String]] = [:]
    ) {
        self.id = id
        self.name = name
        self.baseURL = baseURL
        self.apiKey = apiKey
        self.model = model
        self.authKind = authKind
        self.oauthRefreshToken = oauthRefreshToken
        self.oauthExpiresAt = oauthExpiresAt
        self.oauthAccountID = oauthAccountID
        self.oauthProjectID = oauthProjectID
        self.availableModels = availableModels
        self.modelNames = modelNames
        self.reasoningEffort = reasoningEffort
        self.serviceTier = serviceTier
        self.modelReasoningEfforts = modelReasoningEfforts
    }

    private enum CodingKeys: String, CodingKey {
        case id, name, baseURL, apiKey, model, authKind
        case oauthRefreshToken, oauthExpiresAt, oauthAccountID, oauthProjectID
        case availableModels, modelNames
        case reasoningEffort, serviceTier, modelReasoningEfforts
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        id = try c.decodeIfPresent(UUID.self, forKey: .id) ?? UUID()
        name = try c.decodeIfPresent(String.self, forKey: .name) ?? ""
        baseURL = try c.decodeIfPresent(String.self, forKey: .baseURL) ?? ""
        apiKey = try c.decodeIfPresent(String.self, forKey: .apiKey) ?? ""
        model = try c.decodeIfPresent(String.self, forKey: .model) ?? ""
        authKind = (try? c.decodeIfPresent(AuthKind.self, forKey: .authKind)) ?? .apiKey
        oauthRefreshToken = try c.decodeIfPresent(String.self, forKey: .oauthRefreshToken) ?? ""
        oauthExpiresAt = try c.decodeIfPresent(Double.self, forKey: .oauthExpiresAt) ?? 0
        oauthAccountID = try c.decodeIfPresent(String.self, forKey: .oauthAccountID) ?? ""
        oauthProjectID = try c.decodeIfPresent(String.self, forKey: .oauthProjectID) ?? ""
        availableModels = try c.decodeIfPresent([String].self, forKey: .availableModels) ?? []
        modelNames = try c.decodeIfPresent([String: String].self, forKey: .modelNames) ?? [:]
        reasoningEffort = try c.decodeIfPresent(String.self, forKey: .reasoningEffort) ?? ""
        serviceTier = try c.decodeIfPresent(String.self, forKey: .serviceTier) ?? ""
        modelReasoningEfforts = try c.decodeIfPresent([String: [String]].self, forKey: .modelReasoningEfforts) ?? [:]
    }
}

struct LocalCatalogModel: Codable, Sendable, Equatable, Hashable {
    let id: String
    let name: String
    let releaseDate: String
}

private struct StoredModelCatalog: Codable, Sendable {
    let fetchedAt: Double
    let providers: [String: [LocalCatalogModel]]
}

struct LocalMessage: Codable, Sendable, Equatable, Identifiable {
    enum Role: String, Codable, Sendable { case user, assistant, tool }
    var id = UUID()
    var role: Role
    var text: String
    var toolName: String?
    /// Base64 JPEG, downscaled before it is stored, for multimodal turns.
    var images: [String] = []
    /// Workspace-relative paths written or attached during this turn (shown as ChatGPT-style preview/download cards).
    var files: [String] = []
    /// Extra base64 JPEG frames (e.g. extracted video keyframes) sent to the model without cluttering the user's photo grid.
    var modelImages: [String] = []
    /// Extracted attachment text / metadata sent only to the model so long files never bloat the chat bubble.
    var attachmentContext: String? = nil
    /// Local wall-clock creation time; nil for records persisted before this field existed.
    var createdAt: Date? = nil

    var wireText: String {
        guard let ctx = attachmentContext, !ctx.isEmpty else { return text }
        return text.isEmpty ? ctx : "\(text)\n\n\(ctx)"
    }

    var allWireImages: [String] {
        modelImages.isEmpty ? images : (images + modelImages)
    }

    init(
        id: UUID = UUID(),
        role: Role,
        text: String,
        toolName: String? = nil,
        images: [String] = [],
        files: [String] = [],
        modelImages: [String] = [],
        attachmentContext: String? = nil,
        createdAt: Date? = nil
    ) {
        self.id = id
        self.role = role
        self.text = text
        self.toolName = toolName
        self.images = images
        self.files = files
        self.modelImages = modelImages
        self.attachmentContext = attachmentContext
        self.createdAt = createdAt
    }

    private enum CodingKeys: String, CodingKey {
        case id, role, text, toolName, images, files, modelImages, attachmentContext
    }

    init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        id = try container.decodeIfPresent(UUID.self, forKey: .id) ?? UUID()
        role = try container.decode(Role.self, forKey: .role)
        text = try container.decode(String.self, forKey: .text)
        toolName = try container.decodeIfPresent(String.self, forKey: .toolName)
        images = try container.decodeIfPresent([String].self, forKey: .images) ?? []
        files = try container.decodeIfPresent([String].self, forKey: .files) ?? []
        modelImages = try container.decodeIfPresent([String].self, forKey: .modelImages) ?? []
        attachmentContext = try container.decodeIfPresent(String.self, forKey: .attachmentContext)
    }
}

struct LocalSessionGroup: Codable, Sendable, Equatable, Identifiable {
    var id = UUID()
    var name: String
    var created = Date()
}

/// User-selectable ordering for conversation lists in the iOS sidebar.
/// Defaults to `.lastInput` so whichever session the user last sent a message in
/// automatically floats to the top.
enum LocalSessionSortOrder: String, CaseIterable, Identifiable, Sendable {
    case lastInput
    case created
    case title

    var id: String { rawValue }

    var label: String {
        switch self {
        case .lastInput: return "最后输入"
        case .created: return "创建时间"
        case .title: return "名称排序"
        }
    }
}

struct LocalSession: Codable, Sendable, Equatable, Identifiable {
    var id = UUID()
    var title = ""
    var groupID: UUID?
    var messages: [LocalMessage] = []
    var updated = Date()
    var created: Date? = nil
    var lastInputAt: Date? = nil
    var archivedAt: Date? = nil

    var effectiveLastInput: Date { lastInputAt ?? updated }
    var effectiveCreated: Date { created ?? updated }
    var isArchived: Bool { archivedAt != nil }
}

struct LocalApproval: Identifiable, Sendable, Equatable {
    let id = UUID()
    let tool: String
    let detail: String
}

@MainActor @Observable
final class LocalAgent {
    private(set) var providers: [LocalProvider] = []
    private(set) var catalogModels: [String: [LocalCatalogModel]] = [:]
    private(set) var catalogFetchedAt: Double = 0
    private(set) var catalogLoading = false
    private(set) var oauthModelsRefreshing = false
    private(set) var providerBalances: [UUID: ProviderBalanceSnapshot] = [:]
    private(set) var providerBalanceErrors: [UUID: String] = [:]
    private(set) var providerBalanceLoading: Set<UUID> = []
    private var openaiRefreshTasks: [UUID: Task<LocalProvider, Error>] = [:]
    /// Optional MCP server reachable over HTTP; stdio is unavailable on iOS.
    private(set) var mcpURL: String?
    var mcpError: String?
    private var mcpClient: Client?
    private var mcpTools: [Tool] = []
    private(set) var selectedID: UUID?
    private(set) var groups: [LocalSessionGroup] = []
    private(set) var sessions: [LocalSession] = []
    private(set) var currentID: UUID?
    /// Target group for an unsaved blank draft (`currentID == nil`); promoted into
    /// `sessions` only when the user actually sends the first message.
    private(set) var draftGroupID: UUID?
    private(set) var chatSyncBusy = false
    private(set) var chatSyncLastAt: Date?
    private(set) var chatSyncError: String?
    private(set) var workspaceFileRevision: Int = 0
    private var syncMeta = LocalChatSyncMeta()
    struct ChatFileSyncTransport {
        let existingFiles: @MainActor ([String]) async throws -> Set<String>
        let uploadFile: @MainActor (String, String, String, Data) async throws -> Bool
        let downloadFile: @MainActor (String) async throws -> Data?
    }

    private var syncAccountKeyProvider: (@MainActor () async -> String?)?
    private var syncTransport: (@MainActor (Int64, [HubChatGroupSync], [HubChatSessionSync]) async throws -> HubChatSyncResult?)?
    private var syncFileTransport: ChatFileSyncTransport?
    private var syncDebounceTask: Task<Void, Never>?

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
    /// Per-session active run state so switching conversations or sending in
    /// another window never cancels or truncates an in-flight local reply.
    private(set) var runningSessionIDs: Set<UUID> = []
    /// Per-session live streaming buffers kept separate from `sessions` so
    /// streaming deltas never copy the session array or re-evaluate past messages.
    private(set) var streamingTexts: [UUID: String] = [:]
    private(set) var sessionErrors: [UUID: String] = [:]
    private(set) var sessionTransientStatuses: [UUID: String] = [:]
    private(set) var sessionApprovals: [UUID: LocalApproval] = [:]
    private(set) var sessionPendingQuestions: [UUID: QuestionPromptRequest] = [:]
    private var draftBusy = false
    private var draftError: String?
    private var draftPrepGeneration = 0

    var busy: Bool {
        if let id = currentID { return runningSessionIDs.contains(id) }
        return draftBusy
    }

    func isSessionBusy(_ id: UUID) -> Bool {
        runningSessionIDs.contains(id)
    }

    var streamingSessionID: UUID? {
        guard let id = currentID, let text = streamingTexts[id], !text.isEmpty else { return nil }
        return id
    }

    var streamingText: String {
        guard let id = currentID else { return "" }
        return streamingTexts[id] ?? ""
    }

    var transientStatus: String? {
        currentID.flatMap { sessionTransientStatuses[$0] }
    }

    var error: String? {
        get { currentID.flatMap { sessionErrors[$0] } ?? draftError }
        set {
            if let id = currentID {
                sessionErrors[id] = newValue
            } else {
                draftError = newValue
            }
        }
    }

    /// A tool the owner has not yet allowed in the active session.
    var approval: LocalApproval? {
        currentID.flatMap { sessionApprovals[$0] }
    }

    /// An interactive question raised by the local model in the active session.
    var pendingQuestion: QuestionPromptRequest? {
        currentID.flatMap { sessionPendingQuestions[$0] }
    }

    /// Tools run without asking by default — interruptions lose the task's
    /// momentum. Turn the toggle off to gate writes and network calls behind
    /// per-call approvals; they stay inside the sandbox either way.
    var autoAllowTools = (UserDefaults.standard.object(forKey: "localAutoAllowTools") as? Bool) ?? true {
        didSet { UserDefaults.standard.set(autoAllowTools, forKey: "localAutoAllowTools") }
    }
    private var sessionDecisions: [UUID: CheckedContinuation<Bool, Never>] = [:]
    private var sessionQuestionContinuations: [UUID: CheckedContinuation<String, Never>] = [:]

    /// The provider the next turn uses. Kept as a value so a partially filled
    /// row in the editor never becomes the active one by accident.
    var provider: LocalProvider {
        providers.first { $0.id == selectedID } ?? LocalProvider()
    }

    /// Every tool resolves inside this directory, so a path from the model can
    /// never escape the app's own storage.
    let workspace: URL
    private var sessionTasks: [UUID: Task<Void, Never>] = [:]
    private var foregroundStreamTasks: [UUID: Task<Reply, Error>] = [:]
    private var sessionGenerations: [UUID: Int] = [:]
    private var handoffRequestedGenerations: [UUID: Int] = [:]
    private var foregroundReclaimGenerations: [UUID: Int] = [:]
    private var activeBackgroundJobIDs: [UUID: String] = [:]
    private var pendingFinalizationJobIDs: [UUID: String] = [:]
    private var backgroundHandoffWatcher: Task<Void, Never>?
    private var foregroundReclaimTask: Task<Void, Never>?
    private var isAppInBackground = false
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
        isAppInBackground = UIApplication.shared.applicationState == .background
        load()
        ingestPendingBackgroundCompletions()
        loadCachedCatalog()
        importFromEnvironment()
        BackgroundLLMManager.shared.registerPendingCompletionObserver { [weak self] in
            self?.ingestPendingBackgroundCompletions()
        }
        ContinuedTurnCoordinator.shared.onExpired = { [weak self] in
            self?.handleContinuedProcessingExpired()
        }
        NotificationCenter.default.addObserver(
            forName: UIApplication.didEnterBackgroundNotification,
            object: nil,
            queue: .main
        ) { [weak self] _ in
            Task { @MainActor [weak self] in
                self?.handleDidEnterBackground()
            }
        }
        NotificationCenter.default.addObserver(
            forName: UIApplication.willEnterForegroundNotification,
            object: nil,
            queue: .main
        ) { [weak self] _ in
            Task { @MainActor [weak self] in
                self?.handleWillEnterForeground()
            }
        }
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
    private var catalogURL: URL { configURL.deletingLastPathComponent().appendingPathComponent("models-catalog.json") }
    private var syncMetaURL: URL { configURL.deletingLastPathComponent().appendingPathComponent("chat-sync-meta.json") }

    private nonisolated static func makeStreamingConfiguration(ephemeral: Bool) -> URLSessionConfiguration {
        let config: URLSessionConfiguration = ephemeral ? .ephemeral : .default
        // iOS URLSession.shared caps timeoutIntervalForRequest at 60s regardless of
        // URLRequest.timeoutInterval, which frequently cuts off reasoning models or
        // long document/story generations. Use generous streaming timeouts, enable
        // extended background idle sockets, and disable URL caching so SSE streams
        // never stall on cached or stale connections.
        config.timeoutIntervalForRequest = 900
        config.timeoutIntervalForResource = 3600
        config.waitsForConnectivity = true
        config.allowsExpensiveNetworkAccess = true
        config.allowsConstrainedNetworkAccess = true
        config.shouldUseExtendedBackgroundIdleMode = true
        config.urlCache = nil
        config.requestCachePolicy = .reloadIgnoringLocalCacheData
        config.httpMaximumConnectionsPerHost = 6
        return config
    }

    private let streamingSession: URLSession = URLSession(configuration: LocalAgent.makeStreamingConfiguration(ephemeral: false))

    private static let webToolSession: URLSession = {
        let config = URLSessionConfiguration.default
        config.timeoutIntervalForRequest = 15
        config.timeoutIntervalForResource = 30
        config.waitsForConnectivity = false
        return URLSession(configuration: config)
    }()

    private static let trackedCatalogProviders: Set<String> = [
        "openai", "github-copilot", "google", "deepseek", "volcengine",
        "zhipuai", "moonshotai", "alibaba", "siliconflow", "openrouter",
    ]

    private func loadCachedCatalog() {
        guard case .loaded(let stored) = readProtectedJSON(StoredModelCatalog.self, from: catalogURL) else { return }
        catalogModels = stored.providers
        catalogFetchedAt = stored.fetchedAt
    }

    func displayName(forModelID modelID: String, provider: LocalProvider? = nil) -> String {
        let trimmed = modelID.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return "" }
        if let provider, let mapped = provider.modelNames[trimmed], !mapped.isEmpty {
            return mapped
        }
        if let provider,
           let catalogID = LocalPresets.catalogProviderID(for: provider),
           let entry = catalogModels[catalogID]?.first(where: { $0.id == trimmed }),
           !entry.name.isEmpty {
            return entry.name
        }
        for list in catalogModels.values {
            if let entry = list.first(where: { $0.id == trimmed }), !entry.name.isEmpty {
                return entry.name
            }
        }
        return LocalPresets.fallbackDisplayName(for: trimmed)
    }

    func catalogModelIDs(for provider: LocalProvider) -> [String] {
        guard let catalogID = LocalPresets.catalogProviderID(for: provider),
              let entries = catalogModels[catalogID] else { return [] }
        return entries.map(\.id)
    }

    func refreshModelCatalog(force: Bool = false) async {
        guard !catalogLoading else { return }
        let now = Date().timeIntervalSince1970
        let hasAllTracked = Self.trackedCatalogProviders.isSubset(of: Set(catalogModels.keys))
        if !force, hasAllTracked, now - catalogFetchedAt < 6 * 3600 {
            return
        }
        catalogLoading = true
        defer { catalogLoading = false }
        let tracked = Self.trackedCatalogProviders
        guard let fetched = await LocalOAuthClient.fetchMttyModelCatalog(providerIDs: tracked),
              !fetched.isEmpty else {
            return
        }
        catalogModels = fetched
        catalogFetchedAt = Date().timeIntervalSince1970
        let stored = StoredModelCatalog(fetchedAt: catalogFetchedAt, providers: fetched)
        if let data = try? JSONEncoder().encode(stored) {
            try? FileManager.default.createDirectory(at: catalogURL.deletingLastPathComponent(),
                                                     withIntermediateDirectories: true)
            try? data.write(to: catalogURL, options: Self.writeOptions)
        }
    }

    /// Serializes OpenAI OAuth token refreshes per provider ID so concurrent callers
    /// (background model sync + active chat turn) never replay a single-use rotating
    /// `refresh_token`, and persists the rotated token immediately before returning.
    private func ensureFreshOpenAIToken(for providerID: UUID, force: Bool = false) async throws -> LocalProvider {
        if let existingTask = openaiRefreshTasks[providerID] {
            return try await existingTask.value
        }
        guard let current = providers.first(where: { $0.id == providerID }) else {
            return provider
        }
        guard current.authKind == .openaiOAuth, !current.oauthRefreshToken.isEmpty else {
            return current
        }
        let needsRefresh = force || (current.oauthExpiresAt > 0 && Date().timeIntervalSince1970 + 120 >= current.oauthExpiresAt)
        guard needsRefresh else {
            return current
        }
        let refreshToken = current.oauthRefreshToken
        let accountID = current.oauthAccountID
        let task = Task<LocalProvider, Error> { @MainActor [weak self] in
            let refreshed = try await LocalOAuthClient.refreshOpenAIToken(
                refreshToken: refreshToken,
                existingAccountID: accountID
            )
            guard let self else { return current }
            var updated = self.providers.first(where: { $0.id == providerID }) ?? current
            updated.apiKey = refreshed.accessToken
            if !refreshed.refreshToken.isEmpty { updated.oauthRefreshToken = refreshed.refreshToken }
            updated.oauthExpiresAt = refreshed.expiresAt
            if !refreshed.accountID.isEmpty { updated.oauthAccountID = refreshed.accountID }
            // Persist the rotated refresh_token immediately so a subsequent model-list
            // timeout can never drop the new token and strand the user with a revoked one.
            self.save(updated)
            return updated
        }
        openaiRefreshTasks[providerID] = task
        defer { openaiRefreshTasks.removeValue(forKey: providerID) }
        return try await task.value
    }

    func refreshActiveOAuthModels() async {
        guard !oauthModelsRefreshing else { return }
        oauthModelsRefreshing = true
        defer { oauthModelsRefreshing = false }
        let snapshot = providers
        for item in snapshot where item.isOAuth && !item.apiKey.isEmpty {
            var active = providers.first(where: { $0.id == item.id }) ?? item
            switch active.authKind {
            case .openaiOAuth:
                if let refreshed = try? await ensureFreshOpenAIToken(for: active.id, force: false) {
                    active = refreshed
                }
                let fetched = await LocalOAuthClient.fetchOpenAICodexModels(
                    accessToken: active.apiKey,
                    accountID: active.oauthAccountID
                )
                if !fetched.ids.isEmpty {
                    var latest = providers.first(where: { $0.id == active.id }) ?? active
                    latest.availableModels = fetched.ids
                    latest.modelNames.merge(fetched.names) { _, new in new }
                    if !fetched.efforts.isEmpty {
                        latest.modelReasoningEfforts.merge(fetched.efforts) { _, new in new }
                    }
                    latest.reasoningEffort = effectiveReasoningEffort(for: latest)
                    save(latest)
                }
            case .githubCopilotOAuth:
                let fetched = await LocalOAuthClient.fetchCopilotModels(token: active.apiKey)
                if !fetched.ids.isEmpty {
                    var latest = providers.first(where: { $0.id == active.id }) ?? active
                    latest.availableModels = fetched.ids
                    latest.modelNames.merge(fetched.names) { _, new in new }
                    if !fetched.efforts.isEmpty {
                        latest.modelReasoningEfforts.merge(fetched.efforts) { _, new in new }
                    }
                    latest.reasoningEffort = effectiveReasoningEffort(for: latest)
                    save(latest)
                }
            case .commandCodeOAuth:
                let fetched = await LocalOAuthClient.fetchCommandCodeModels(apiKey: active.apiKey)
                if !fetched.ids.isEmpty {
                    var latest = providers.first(where: { $0.id == active.id }) ?? active
                    latest.availableModels = fetched.ids
                    latest.modelNames.merge(fetched.names) { _, new in new }
                    if !fetched.efforts.isEmpty {
                        latest.modelReasoningEfforts.merge(fetched.efforts) { _, new in new }
                    }
                    latest.reasoningEffort = effectiveReasoningEffort(for: latest)
                    save(latest)
                }
            case .apiKey:
                break
            }
        }
    }

    static let managedMiaoWalletProviderID = UUID(uuidString: "00000000-0000-4000-8000-6D69616F636E")!

    func balanceKind(for item: LocalProvider) -> ProviderBalanceKind {
        ProviderBalance.detectKind(
            authKindWire: item.authKind.rawValue,
            baseURL: item.baseURL,
            isManagedMiaoWallet: item.id == Self.managedMiaoWalletProviderID
        )
    }

    func refreshProviderBalance(for providerID: UUID, force: Bool = false) async {
        guard !providerBalanceLoading.contains(providerID) else { return }
        guard let initial = providers.first(where: { $0.id == providerID }) else { return }
        let kind = balanceKind(for: initial)
        if kind == .miaoWallet { return }
        if !ProviderBalance.supportsLiveQuery(for: kind) {
            providerBalances[providerID] = ProviderBalance.consoleOnlySnapshot(kind: kind, baseURL: initial.baseURL)
            providerBalanceErrors[providerID] = nil
            return
        }
        if !force, let cached = providerBalances[providerID],
           Date().timeIntervalSince(cached.fetchedAt) < 90 {
            return
        }
        providerBalanceLoading.insert(providerID)
        providerBalanceErrors[providerID] = nil
        defer { providerBalanceLoading.remove(providerID) }

        var active = initial
        if active.authKind == .openaiOAuth {
            if let refreshed = try? await ensureFreshOpenAIToken(for: providerID, force: false) {
                active = refreshed
            }
        }
        do {
            let snap = try await ProviderBalance.fetch(
                kind: kind,
                baseURL: active.baseURL,
                apiKey: active.apiKey,
                oauthAccountID: active.oauthAccountID
            )
            providerBalances[providerID] = snap
            providerBalanceErrors[providerID] = nil
        } catch ProviderBalanceError.unauthorized where active.authKind == .openaiOAuth && !active.oauthRefreshToken.isEmpty {
            do {
                let refreshed = try await ensureFreshOpenAIToken(for: providerID, force: true)
                let snap = try await ProviderBalance.fetch(
                    kind: kind,
                    baseURL: refreshed.baseURL,
                    apiKey: refreshed.apiKey,
                    oauthAccountID: refreshed.oauthAccountID
                )
                providerBalances[providerID] = snap
                providerBalanceErrors[providerID] = nil
            } catch let err as ProviderBalanceError {
                providerBalanceErrors[providerID] = err.userMessage
            } catch {
                providerBalanceErrors[providerID] = "余额查询失败：\(error.localizedDescription)"
            }
        } catch let err as ProviderBalanceError {
            providerBalanceErrors[providerID] = err.userMessage
        } catch {
            providerBalanceErrors[providerID] = "余额查询失败：\(error.localizedDescription)"
        }
    }

    func applyManagedMiaoWallet(_ wallet: MiaoWalletSnapshot) {
        let existing = providers.first { $0.id == Self.managedMiaoWalletProviderID }
        let models = wallet.models.isEmpty ? ["deepseek-v4-1-flash-261214"] : wallet.models
        let chosenModel: String
        if let currentModel = existing?.model, !currentModel.isEmpty, models.contains(currentModel) {
            chosenModel = currentModel
        } else {
            chosenModel = models.first ?? "deepseek-v4-1-flash-261214"
        }
        let updated = LocalProvider(
            id: Self.managedMiaoWalletProviderID,
            name: wallet.displayName.isEmpty ? "miao.biz 钱包" : wallet.displayName,
            baseURL: wallet.baseURL,
            apiKey: wallet.apiKey,
            model: chosenModel,
            authKind: .apiKey,
            availableModels: models,
            modelNames: existing?.modelNames ?? [:],
            reasoningEffort: existing?.reasoningEffort ?? "",
            serviceTier: existing?.serviceTier ?? "",
            modelReasoningEfforts: existing?.modelReasoningEfforts ?? [:]
        )
        let hadReadyProvider = selectedID != nil && !provider.apiKey.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty && !provider.model.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
        save(updated)
        if !hadReadyProvider {
            select(updated.id)
        }
    }

    func removeManagedMiaoWallet() {
        if providers.contains(where: { $0.id == Self.managedMiaoWalletProviderID }) {
            remove(Self.managedMiaoWalletProviderID)
        }
    }

    func save(_ next: LocalProvider) {
        var sanitized = next
        if !sanitized.model.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            sanitized.reasoningEffort = effectiveReasoningEffort(for: sanitized)
        }
        if let index = providers.firstIndex(where: { $0.id == sanitized.id }) { providers[index] = sanitized }
        else { providers.append(sanitized) }
        if selectedID == nil { selectedID = sanitized.id }
        store()
    }

    func select(_ id: UUID?) {
        selectedID = id
        store()
    }

    static func reasoningEffortLabel(_ raw: String) -> String {
        switch raw.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() {
        case "": return "默认"
        case "none": return "关闭"
        case "enabled": return "开启"
        case "minimal": return "极低"
        case "low": return "低"
        case "medium": return "中"
        case "high": return "高"
        case "xhigh": return "极高"
        case "max": return "最大"
        default: return raw
        }
    }

    static func serviceTierLabel(_ raw: String) -> String {
        switch raw.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() {
        case "", "default", "auto": return "标准"
        case "priority": return "快速"
        case "ultrafast": return "极速"
        case "flex": return "弹性"
        default: return raw
        }
    }

    private enum ReasoningWireDialect {
        case openaiResponses
        case githubCopilot
        case commandCode
        case volcengineArk
        case deepseek
        case zhipu
        case dashscope
        case openaiChat
    }

    private static func reasoningDialect(for provider: LocalProvider) -> ReasoningWireDialect {
        switch provider.authKind {
        case .openaiOAuth: return .openaiResponses
        case .githubCopilotOAuth: return .githubCopilot
        case .commandCodeOAuth: return .commandCode
        case .apiKey: break
        }
        let host = (URL(string: provider.baseURL)?.host ?? provider.baseURL).lowercased()
        if host.contains("volces.com") || host.contains("miao.biz") { return .volcengineArk }
        if host.contains("deepseek.com") { return .deepseek }
        if host.contains("bigmodel.cn") { return .zhipu }
        if host.contains("dashscope.aliyuncs.com") { return .dashscope }
        return .openaiChat
    }

    private static func isClearlyNonReasoningModel(_ model: String) -> Bool {
        let lower = model.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        guard !lower.isEmpty else { return true }
        let leaf = lower.split(separator: "/").last.map(String.init) ?? lower
        let nonReasoningPrefixes = [
            "gpt-4o", "gpt-4.1", "gpt-4-", "gpt-3.5",
            "qwen-turbo", "qwen-long",
            "doubao-lite", "doubao-pro",
        ]
        if nonReasoningPrefixes.contains(where: { leaf.hasPrefix($0) }) {
            return true
        }
        return false
    }

    func supportedReasoningEfforts(for provider: LocalProvider) -> [String] {
        // Explicit live capability list from OAuth /models (including empty `[]` for
        // non-reasoning models like Copilot `gpt-4.1`) always takes precedence.
        if let fetched = provider.modelReasoningEfforts[provider.model] {
            return fetched
        }
        let modelLower = provider.model.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        guard !modelLower.isEmpty else { return [] }
        let leaf = modelLower.split(separator: "/").last.map(String.init) ?? modelLower
        let dialect = Self.reasoningDialect(for: provider)

        switch dialect {
        case .openaiResponses:
            if Self.isClearlyNonReasoningModel(leaf) { return [] }
            if leaf.contains("codex-mini") || leaf.hasPrefix("o1") || leaf.hasPrefix("o3") || leaf.hasPrefix("o4") {
                return ["low", "medium", "high"]
            }
            return ["low", "medium", "high", "xhigh"]
        case .githubCopilot, .commandCode:
            if Self.isClearlyNonReasoningModel(leaf) { return [] }
            return ["low", "medium", "high"]
        case .volcengineArk:
            if Self.isClearlyNonReasoningModel(leaf) { return [] }
            return ["minimal", "low", "medium", "high"]
        case .deepseek:
            if leaf == "deepseek-reasoner" { return [] }
            if leaf == "deepseek-chat" { return ["none", "high"] }
            return ["none", "low", "high", "max"]
        case .zhipu:
            return ["none", "enabled"]
        case .dashscope:
            if Self.isClearlyNonReasoningModel(leaf) { return [] }
            return ["none", "low", "medium", "high"]
        case .openaiChat:
            if Self.isClearlyNonReasoningModel(leaf) { return [] }
            let host = (URL(string: provider.baseURL)?.host ?? provider.baseURL).lowercased()
            if (host.contains("openai.com") || host.contains("openrouter.ai")),
               (leaf.hasPrefix("gpt-6") || leaf.hasPrefix("gpt-5.4") || leaf.hasPrefix("gpt-5.5") || leaf.hasPrefix("gpt-5.6")) {
                return ["low", "medium", "high", "xhigh"]
            }
            return ["low", "medium", "high"]
        }
    }

    func effectiveReasoningEffort(for provider: LocalProvider) -> String {
        let raw = provider.reasoningEffort.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !raw.isEmpty else { return "" }
        let supported = supportedReasoningEfforts(for: provider)
        if let matched = supported.first(where: { $0.caseInsensitiveCompare(raw) == .orderedSame }) {
            return matched
        }
        return ""
    }

    private func applyReasoningParameters(to chatBody: inout [String: Any], for active: LocalProvider) {
        let effort = effectiveReasoningEffort(for: active)
        guard !effort.isEmpty else { return }
        switch Self.reasoningDialect(for: active) {
        case .volcengineArk:
            if effort == "none" || effort == "minimal" {
                chatBody["thinking"] = ["type": "disabled"]
                chatBody["reasoning_effort"] = "minimal"
            } else {
                chatBody["thinking"] = ["type": "enabled"]
                chatBody["reasoning_effort"] = effort
            }
        case .deepseek:
            if effort == "none" {
                chatBody["thinking"] = ["type": "disabled"]
            } else {
                chatBody["thinking"] = ["type": "enabled"]
                chatBody["reasoning_effort"] = effort
            }
        case .zhipu:
            chatBody["thinking"] = ["type": effort == "none" ? "disabled" : "enabled"]
        case .dashscope:
            switch effort {
            case "none":
                chatBody["enable_thinking"] = false
            case "low":
                chatBody["enable_thinking"] = true
                chatBody["thinking_budget"] = 2048
            case "medium":
                chatBody["enable_thinking"] = true
                chatBody["thinking_budget"] = 8192
            default:
                chatBody["enable_thinking"] = true
                chatBody["thinking_budget"] = 24576
            }
        case .openaiResponses, .githubCopilot, .commandCode, .openaiChat:
            chatBody["reasoning_effort"] = effort
        }
    }

    func supportsServiceTier(for provider: LocalProvider) -> Bool {
        if provider.authKind == .openaiOAuth { return true }
        let base = provider.baseURL.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        return base.contains("openai.com") || base.contains("chatgpt.com")
    }

    func supportedServiceTiers(for provider: LocalProvider) -> [String] {
        if provider.authKind == .openaiOAuth {
            return ["", "priority", "ultrafast"]
        }
        return ["", "priority", "flex"]
    }

    func updateActiveReasoningEffort(_ effort: String) {
        guard let index = providers.firstIndex(where: { $0.id == selectedID }) else { return }
        providers[index].reasoningEffort = effort.trimmingCharacters(in: .whitespacesAndNewlines)
        store()
    }

    func updateActiveServiceTier(_ tier: String) {
        guard let index = providers.firstIndex(where: { $0.id == selectedID }) else { return }
        providers[index].serviceTier = tier.trimmingCharacters(in: .whitespacesAndNewlines)
        store()
    }

    func resetActiveProviderTuning() {
        guard let index = providers.firstIndex(where: { $0.id == selectedID }) else { return }
        providers[index].reasoningEffort = ""
        providers[index].serviceTier = ""
        store()
    }

    var composerModelLabel: String {
        let active = provider
        let baseName = displayName(forModelID: active.model, provider: active)
        var parts: [String] = [baseName.isEmpty ? active.model : baseName]
        let effectiveEffort = effectiveReasoningEffort(for: active)
        if !effectiveEffort.isEmpty {
            parts.append(Self.reasoningEffortLabel(effectiveEffort))
        }
        if !active.serviceTier.isEmpty && supportsServiceTier(for: active) {
            parts.append(Self.serviceTierLabel(active.serviceTier))
        }
        return parts.joined(separator: " · ")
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
        guard configLoadBlocked || groupsLoadBlocked || historyLoadBlocked else {
            ingestPendingBackgroundCompletions()
            return
        }
        let pendingNonEmpty = sessions.filter { !$0.messages.isEmpty }
        load()
        ingestPendingBackgroundCompletions()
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

        if case .loaded(let meta) = readProtectedJSON(LocalChatSyncMeta.self, from: syncMetaURL) {
            syncMeta = meta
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

        let hadEmptySessions = sessions.contains { $0.messages.isEmpty }
        if hadEmptySessions {
            sessions.removeAll { $0.messages.isEmpty }
            if !historyLoadBlocked {
                persist()
            }
        }

        // Start on a clean unsaved draft (`currentID == nil`) without adding an
        // empty conversation into `sessions` or `sessions.json`. An empty chat
        // only becomes a saved conversation once the user sends its first message.
        if let activeID = currentID, !sessions.contains(where: { $0.id == activeID }) {
            currentID = nil
        }
    }

    private func persist() {
        guard !historyLoadBlocked else { return }
        let nonEmpty = sessions.filter { !$0.messages.isEmpty }
        guard let data = try? JSONEncoder().encode(nonEmpty) else { return }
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
        draftGroupID = groupID.flatMap { id in groups.contains(where: { $0.id == id }) ? id : nil }
        currentID = nil
    }

    func selectSession(_ id: UUID) {
        guard sessions.contains(where: { $0.id == id }) else { return }
        draftGroupID = nil
        currentID = id
    }

    func renameSession(_ id: UUID, title: String) {
        guard let index = sessions.firstIndex(where: { $0.id == id }) else { return }
        sessions[index].title = title.trimmingCharacters(in: .whitespacesAndNewlines)
        sessions[index].updated = Date()
        markSessionDirty(id)
        persist()
        scheduleChatSync()
    }

    var activeSessions: [LocalSession] {
        sessions.filter { !$0.isArchived }
    }

    var archivedSessions: [LocalSession] {
        sessions
            .filter { $0.isArchived }
            .sorted { ($0.archivedAt ?? $0.updated) > ($1.archivedAt ?? $1.updated) }
    }

    func archiveSession(_ id: UUID) {
        guard let index = sessions.firstIndex(where: { $0.id == id }) else { return }
        let now = Date()
        sessions[index].archivedAt = now
        sessions[index].updated = now
        if currentID == id {
            currentID = nil
            draftGroupID = nil
        }
        markSessionDirty(id)
        persist()
        scheduleChatSync()
    }

    func unarchiveSession(_ id: UUID) {
        guard let index = sessions.firstIndex(where: { $0.id == id }) else { return }
        sessions[index].archivedAt = nil
        sessions[index].updated = Date()
        markSessionDirty(id)
        persist()
        scheduleChatSync()
    }

    func deleteSession(_ id: UUID) {
        stop(sessionID: id)
        sessions.removeAll { $0.id == id }
        sessionErrors.removeValue(forKey: id)
        if currentID == id {
            currentID = sessions.first(where: { !$0.isArchived })?.id
            draftGroupID = nil
        }
        markSessionDeleted(id)
        persist()
        scheduleChatSync()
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
        markGroupDirty(group.id)
        persistGroups()
        scheduleChatSync()
        return group
    }

    func renameGroup(_ id: UUID, name: String) {
        let trimmed = name.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty, let index = groups.firstIndex(where: { $0.id == id }) else { return }
        groups[index].name = trimmed
        markGroupDirty(id)
        persistGroups()
        scheduleChatSync()
    }

    func deleteGroup(_ id: UUID) {
        let now = Date()
        groups.removeAll { $0.id == id }
        if draftGroupID == id { draftGroupID = nil }
        var affected: [UUID] = []
        for index in sessions.indices where sessions[index].groupID == id {
            sessions[index].groupID = nil
            sessions[index].updated = now
            affected.append(sessions[index].id)
        }
        markGroupDeleted(id, at: now)
        for sid in affected { markSessionDirty(sid) }
        persistGroups()
        persist()
        scheduleChatSync()
    }

    func moveSession(_ id: UUID, to groupID: UUID?) {
        guard let index = sessions.firstIndex(where: { $0.id == id }) else { return }
        if let groupID, !groups.contains(where: { $0.id == groupID }) { return }
        sessions[index].groupID = groupID
        sessions[index].updated = Date()
        markSessionDirty(id)
        persist()
        scheduleChatSync()
    }

    func clear() {
        if let id = currentID {
            stop(sessionID: id)
            sessionErrors.removeValue(forKey: id)
            if let index = sessions.firstIndex(where: { $0.id == id }) {
                draftGroupID = sessions[index].groupID
                sessions.remove(at: index)
                currentID = nil
                markSessionDeleted(id)
                persist()
                scheduleChatSync()
            }
        } else {
            stop()
        }
    }

    // MARK: turn

    func send(_ text: String, images: [UIImage] = []) {
        let prompt = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard (!prompt.isEmpty || !images.isEmpty), !busy, ready else { return }
        let targetID = currentID
        let targetDraftGroupID = draftGroupID
        error = nil
        let maxEdge: CGFloat = images.count > 6 ? 768 : 1024
        let quality: CGFloat = images.count > 6 ? 0.65 : 0.72
        let encoded = images.compactMap { Self.jpeg($0, maxEdge: maxEdge, quality: quality) }
        let title = prompt.isEmpty ? "（\(max(1, encoded.count)) 张图片）" : prompt
        let userMessage = LocalMessage(role: .user, text: prompt.isEmpty ? title : prompt, images: encoded, createdAt: Date())
        appendUserMessageAndRun(
            userMessage,
            title: title,
            preferredSessionID: targetID,
            preferredDraftGroupID: targetDraftGroupID
        )
    }

    func send(_ text: String, attachments: [ComposerAttachment]) async {
        let prompt = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard (!prompt.isEmpty || !attachments.isEmpty), !busy, ready else { return }
        let targetID = currentID
        let targetDraftGroupID = draftGroupID
        error = nil
        if attachments.isEmpty {
            let userMessage = LocalMessage(role: .user, text: prompt, createdAt: Date())
            appendUserMessageAndRun(
                userMessage,
                title: prompt,
                preferredSessionID: targetID,
                preferredDraftGroupID: targetDraftGroupID
            )
            return
        }

        let prepGeneration: Int
        if let sid = targetID {
            let nextGen = sessionGenerations[sid, default: 0] + 1
            sessionGenerations[sid] = nextGen
            prepGeneration = nextGen
            runningSessionIDs.insert(sid)
        } else {
            draftPrepGeneration += 1
            prepGeneration = draftPrepGeneration
            draftBusy = true
        }
        beginBackgroundRun()

        let workspaceRoot = workspace
        let prepared = await Self.prepareAttachments(attachments, workspace: workspaceRoot)
        if let sid = targetID {
            guard sessionGenerations[sid] == prepGeneration, runningSessionIDs.contains(sid), !Task.isCancelled else {
                endBackgroundRunIfIdle()
                return
            }
        } else {
            guard draftPrepGeneration == prepGeneration, draftBusy, !Task.isCancelled else {
                endBackgroundRunIfIdle()
                return
            }
            draftBusy = false
        }
        let defaultLabel: String
        if !prompt.isEmpty {
            defaultLabel = prompt
        } else if !prepared.images.isEmpty && prepared.files.isEmpty {
            defaultLabel = prepared.images.count == 1 ? "（图片）" : "（\(prepared.images.count) 张图片）"
        } else if prepared.files.count == 1, let firstName = attachments.first?.name, !firstName.isEmpty {
            defaultLabel = "（附件：\(firstName)）"
        } else {
            defaultLabel = "（\(attachments.count) 个附件）"
        }

        let userMessage = LocalMessage(
            role: .user,
            text: prompt.isEmpty ? defaultLabel : prompt,
            images: prepared.images,
            files: prepared.files,
            modelImages: prepared.modelImages,
            attachmentContext: prepared.context,
            createdAt: Date()
        )
        appendUserMessageAndRun(
            userMessage,
            title: defaultLabel,
            preferredSessionID: targetID,
            preferredDraftGroupID: targetDraftGroupID
        )
    }

    private func appendUserMessageAndRun(
        _ userMessage: LocalMessage,
        title: String,
        preferredSessionID: UUID?,
        preferredDraftGroupID: UUID?
    ) {
        let now = Date()
        let targetSessionID: UUID
        if let sid = preferredSessionID, let index = sessions.firstIndex(where: { $0.id == sid }) {
            sessions[index].messages.append(userMessage)
            sessions[index].archivedAt = nil
            sessions[index].lastInputAt = now
            sessions[index].updated = now
            if sessions[index].title.isEmpty {
                sessions[index].title = String(title.prefix(30))
            }
            targetSessionID = sessions[index].id
        } else {
            let session = LocalSession(
                title: String(title.prefix(30)),
                groupID: preferredDraftGroupID,
                messages: [userMessage],
                updated: now,
                created: now,
                lastInputAt: now
            )
            sessions.insert(session, at: 0)
            if currentID == nil {
                currentID = session.id
                draftGroupID = nil
            }
            targetSessionID = session.id
        }
        markSessionDirty(targetSessionID)
        persist()
        startRun(for: targetSessionID)
    }

    private func isActiveRun(generation: Int, sessionID: UUID) -> Bool {
        sessionGenerations[sessionID] == generation
    }

    private func startRun(
        for sessionID: UUID,
        initialContinuationPrefix: String? = nil,
        initialWrittenFiles: [String] = []
    ) {
        sessionTasks[sessionID]?.cancel()
        let generation = sessionGenerations[sessionID, default: 0] + 1
        sessionGenerations[sessionID] = generation
        sessionErrors[sessionID] = nil
        sessionTransientStatuses.removeValue(forKey: sessionID)
        runningSessionIDs.insert(sessionID)
        AppNotifications.shared.ensureTaskNotificationPermissionIfNeeded()
        beginBackgroundRun()
        let sessionTitle = sessions.first(where: { $0.id == sessionID })?.title ?? "Miao"
        ContinuedTurnCoordinator.shared.beginTurn(sessionID: sessionID, title: sessionTitle)
        sessionTasks[sessionID] = Task { [weak self] in
            guard let self else { return }
            let didComplete = await self.run(
                generation: generation,
                sessionID: sessionID,
                initialContinuationPrefix: initialContinuationPrefix,
                initialWrittenFiles: initialWrittenFiles
            )
            if self.sessionGenerations[sessionID] == generation {
                self.sessionTransientStatuses.removeValue(forKey: sessionID)
                self.runningSessionIDs.remove(sessionID)
                self.sessionTasks.removeValue(forKey: sessionID)
                self.handoffRequestedGenerations.removeValue(forKey: sessionID)
                let remainingActiveID = self.runningSessionIDs.first
                if didComplete,
                   !Task.isCancelled,
                   (self.sessionErrors[sessionID]?.isEmpty ?? true),
                   let finished = self.sessions.first(where: { $0.id == sessionID }),
                   let lastAssistant = finished.messages.last,
                   lastAssistant.role == .assistant {
                    if let remainingActiveID {
                        let remainingTitle = self.sessions.first(where: { $0.id == remainingActiveID })?.title ?? "Miao"
                        ContinuedTurnCoordinator.shared.switchActiveSession(
                            to: remainingActiveID,
                            title: remainingTitle,
                            charCount: self.streamingTexts[remainingActiveID]?.count ?? 0
                        )
                        await AppNotifications.shared.notifyLocalTaskCompletedAsync(
                            sessionID: sessionID,
                            title: finished.title,
                            preview: lastAssistant.text
                        )
                    } else {
                        let alertedInIsland = await ContinuedTurnCoordinator.shared.endTurnCompleted(
                            sessionID: sessionID,
                            title: finished.title,
                            preview: lastAssistant.text,
                            charCount: lastAssistant.text.count
                        )
                        if !alertedInIsland {
                            await AppNotifications.shared.notifyLocalTaskCompletedAsync(
                                sessionID: sessionID,
                                title: finished.title,
                                preview: lastAssistant.text
                            )
                        }
                    }
                } else if let remainingActiveID {
                    let remainingTitle = self.sessions.first(where: { $0.id == remainingActiveID })?.title ?? "Miao"
                    ContinuedTurnCoordinator.shared.switchActiveSession(
                        to: remainingActiveID,
                        title: remainingTitle,
                        charCount: self.streamingTexts[remainingActiveID]?.count ?? 0
                    )
                } else {
                    ContinuedTurnCoordinator.shared.endTurnDismiss(sessionID: sessionID)
                }
                self.markSessionDirty(sessionID)
                self.scheduleChatSync(delayMs: 800)
            }
            self.finalizeBackgroundJobIfNeeded(for: sessionID)
            self.endBackgroundRunIfIdle()
        }
    }

    /// True when the active session ended with a partial/existing assistant reply
    /// that can be seamlessly continued from its cutoff point without discarding it.
    var canContinueLast: Bool {
        guard !busy, ready,
              let session = sessions.first(where: { $0.id == currentID }),
              let last = session.messages.last,
              last.role == .assistant,
              !last.text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty,
              session.messages.contains(where: { $0.role == .user })
        else { return false }
        return true
    }

    /// Seamlessly continues generating from the end of the last assistant reply
    /// (for example after an offline/network cutoff) without discarding what was
    /// already written.
    func continueLast() {
        guard !busy, ready,
              let index = sessions.firstIndex(where: { $0.id == currentID }),
              let last = sessions[index].messages.last,
              last.role == .assistant
        else { return }
        let partial = last.text
        let preservedFiles = last.files
        guard !partial.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else {
            retryLast()
            return
        }
        // Keep the existing on-disk snapshot untouched until this continuation
        // commits or stops, so an OS kill mid-resume can never lose `partial`.
        sessions[index].messages.removeLast()
        let targetSessionID = sessions[index].id
        streamingTexts[targetSessionID] = partial
        sessionErrors[targetSessionID] = nil
        startRun(
            for: targetSessionID,
            initialContinuationPrefix: partial,
            initialWrittenFiles: preservedFiles
        )
    }

    /// Drops the tail of the current Session (the answer and its tool traffic)
    /// and runs the last prompt again.
    func retryLast() {
        guard !busy, ready, let index = sessions.firstIndex(where: { $0.id == currentID }) else { return }
        var list = sessions[index].messages
        while let last = list.last, last.role == .assistant || last.role == .tool { list.removeLast() }
        guard list.contains(where: { $0.role == .user }) else { return }
        sessions[index].messages = list
        sessions[index].updated = Date()
        let targetSessionID = sessions[index].id
        markSessionDirty(targetSessionID)
        persist()
        sessionErrors[targetSessionID] = nil
        startRun(for: targetSessionID)
    }

    struct RewindDraft: Sendable {
        let text: String
        let attachments: [ComposerAttachment]
    }

    /// Rewinds the current Session to just before `messageID` (stopping any
    /// in-flight generation first) and reports both the text and any attached
    /// photos/files to put back in the composer, so the user edits instead of retyping.
    func rewind(before messageID: UUID) -> RewindDraft? {
        if busy { stop() }
        guard let index = sessions.firstIndex(where: { $0.id == currentID }),
              let position = sessions[index].messages.firstIndex(where: { $0.id == messageID })
        else { return nil }
        let target = sessions[index].messages[position]
        var restoredAttachments: [ComposerAttachment] = []
        for (imgIdx, encoded) in target.images.enumerated() {
            if let data = Data(base64Encoded: encoded), !data.isEmpty {
                restoredAttachments.append(ComposerAttachment(
                    id: UUID(),
                    name: "图片 \(imgIdx + 1).jpg",
                    mimeType: "image/jpeg",
                    data: data
                ))
            }
        }
        for relPath in target.files {
            if let localFile = localDownloadedFile(for: relPath) {
                restoredAttachments.append(ComposerAttachment(
                    id: UUID(),
                    name: localFile.name,
                    mimeType: localFile.mimeType,
                    data: Data(),
                    fileURL: localFile.localURL,
                    byteSize: localFile.size,
                    isTemporaryFile: false
                ))
            }
        }
        let rawText = target.text
        let isSyntheticPlaceholder = !restoredAttachments.isEmpty && (
            rawText == "（图片）"
                || (rawText.hasPrefix("（") && rawText.hasSuffix("张图片）"))
                || (rawText.hasPrefix("（附件：") && rawText.hasSuffix("）"))
                || (rawText.hasPrefix("（") && rawText.hasSuffix("个附件）"))
        )
        let editableText = isSyntheticPlaceholder ? "" : rawText
        let targetSessionID = sessions[index].id
        sessions[index].messages.removeSubrange(position...)
        if sessions[index].messages.isEmpty {
            draftGroupID = sessions[index].groupID
            sessions.remove(at: index)
            currentID = nil
            markSessionDeleted(targetSessionID)
        } else {
            sessions[index].updated = Date()
            markSessionDirty(targetSessionID)
        }
        error = nil
        persist()
        scheduleChatSync()
        return RewindDraft(text: editableText, attachments: restoredAttachments)
    }

    func stop() {
        if let id = currentID {
            stop(sessionID: id)
        } else {
            draftPrepGeneration += 1
            draftBusy = false
            draftError = nil
            endBackgroundRunIfIdle()
        }
    }

    func stop(sessionID: UUID) {
        sessionGenerations[sessionID, default: 0] += 1
        handoffRequestedGenerations.removeValue(forKey: sessionID)
        foregroundReclaimGenerations.removeValue(forKey: sessionID)
        foregroundStreamTasks.removeValue(forKey: sessionID)?.cancel()
        if let bgJobID = activeBackgroundJobIDs.removeValue(forKey: sessionID) {
            BackgroundLLMManager.shared.cancel(jobID: bgJobID)
        }
        finalizeBackgroundJobIfNeeded(for: sessionID)
        commitStreamingDraftIfNeeded(for: sessionID)
        sessionDecisions.removeValue(forKey: sessionID)?.resume(returning: false)
        sessionApprovals.removeValue(forKey: sessionID)
        sessionQuestionContinuations.removeValue(forKey: sessionID)?.resume(returning: "用户取消了当前任务。")
        sessionPendingQuestions.removeValue(forKey: sessionID)
        sessionTasks.removeValue(forKey: sessionID)?.cancel()
        sessionErrors.removeValue(forKey: sessionID)
        sessionTransientStatuses.removeValue(forKey: sessionID)
        runningSessionIDs.remove(sessionID)
        if let remainingActiveID = runningSessionIDs.first {
            let remainingTitle = sessions.first(where: { $0.id == remainingActiveID })?.title ?? "Miao"
            ContinuedTurnCoordinator.shared.switchActiveSession(
                to: remainingActiveID,
                title: remainingTitle,
                charCount: streamingTexts[remainingActiveID]?.count ?? 0
            )
        } else {
            ContinuedTurnCoordinator.shared.endTurnDismiss(sessionID: sessionID)
        }
        endBackgroundRunIfIdle()
        persist()
    }

    private func clearStreamingDraft(for sessionID: UUID) {
        streamingTexts.removeValue(forKey: sessionID)
    }

    @discardableResult
    private func commitStreamingDraftIfNeeded(
        for sessionID: UUID,
        files: [String] = [],
        images: [String] = []
    ) -> Bool {
        let draftText = streamingTexts.removeValue(forKey: sessionID) ?? ""
        guard !draftText.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || !files.isEmpty || !images.isEmpty,
              let sIdx = sessions.firstIndex(where: { $0.id == sessionID }) else {
            return false
        }
        sessions[sIdx].messages.append(LocalMessage(role: .assistant, text: draftText, images: images, files: files, createdAt: Date()))
        sessions[sIdx].updated = Date()
        return true
    }

    /// Answer the pending approval for the active session. Denying reports back
    /// to the model as a tool failure instead of silently skipping the call.
    func resolve(_ approved: Bool) {
        guard let id = currentID else { return }
        sessionApprovals.removeValue(forKey: id)
        sessionDecisions.removeValue(forKey: id)?.resume(returning: approved)
    }

    /// Submit or skip an interactive `ask_question` prompt raised by the local model.
    func resolveQuestion(answers: [[String]], rejected: Bool) {
        guard let id = currentID else { return }
        let request = sessionPendingQuestions.removeValue(forKey: id)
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
        sessionQuestionContinuations.removeValue(forKey: id)?.resume(returning: formatted)
    }

    private func allowed(_ call: ToolCall, sessionID: UUID) async -> Bool {
        if autoAllowTools { return true }
        // Reading the workspace or asking the user a structured question needs no approval gate.
        if call.name == "list_files" || call.name == "read_file" || call.name == "ask_question" { return true }
        sessionApprovals[sessionID] = LocalApproval(tool: call.name, detail: call.arguments)
        return await withCheckedContinuation { continuation in
            sessionDecisions[sessionID] = continuation
        }
    }

    private func handleDidEnterBackground() {
        isAppInBackground = true
        foregroundReclaimTask?.cancel()
        foregroundReclaimTask = nil
        if !runningSessionIDs.isEmpty || draftBusy {
            beginBackgroundRun()
        }
        startBackgroundHandoffWatcherIfNeeded()
    }

    private func handleWillEnterForeground() {
        isAppInBackground = false
        backgroundHandoffWatcher?.cancel()
        backgroundHandoffWatcher = nil
        ingestPendingBackgroundCompletions()
        scheduleForegroundReclaimIfNeeded()
        // Reconcile Live Activity state upon returning to Miao:
        // - Clear any completed or orphaned Dynamic Island activities right away.
        // - Keep any actively running session's compact Live Activity in sync.
        let activeID = currentID.flatMap { runningSessionIDs.contains($0) ? $0 : nil } ?? runningSessionIDs.first
        let title = activeID.flatMap { id in sessions.first(where: { $0.id == id })?.title } ?? "Miao"
        ContinuedTurnCoordinator.shared.reconcileOnForeground(
            runningSessionIDs: runningSessionIDs,
            activeSessionID: activeID,
            activeTitle: title
        )
    }

    /// Background `URLSession` tasks started while the app was already in the
    /// background are forced by iOS to `isDiscretionary = true` and may stay parked
    /// indefinitely on battery power. When the user returns to foreground, reclaim
    /// any parked/stalled background job back to live foreground streaming, while
    /// allowing jobs that are actively receiving bytes to finish without restarting.
    private func scheduleForegroundReclaimIfNeeded() {
        guard !activeBackgroundJobIDs.isEmpty else { return }
        foregroundReclaimTask?.cancel()
        foregroundReclaimTask = Task { @MainActor [weak self] in
            defer { self?.foregroundReclaimTask = nil }
            guard let self else { return }
            let immediateIDs = self.activeBackgroundJobIDs.compactMap { sessionID, jobID -> (UUID, String)? in
                BackgroundLLMManager.shared.receivedBytes(for: jobID) == 0 ? (sessionID, jobID) : nil
            }
            for (sessionID, jobID) in immediateIDs {
                self.reclaimBackgroundJobToForeground(sessionID: sessionID, jobID: jobID)
            }
            guard !self.activeBackgroundJobIDs.isEmpty else { return }
            var baselineBytes: [String: Int] = [:]
            for (_, jobID) in self.activeBackgroundJobIDs {
                baselineBytes[jobID] = BackgroundLLMManager.shared.receivedBytes(for: jobID)
            }
            try? await Task.sleep(for: .milliseconds(2500))
            guard !Task.isCancelled, !self.isAppInBackground else { return }
            for (sessionID, jobID) in self.activeBackgroundJobIDs {
                let currentBytes = BackgroundLLMManager.shared.receivedBytes(for: jobID)
                let previousBytes = baselineBytes[jobID] ?? 0
                if currentBytes <= previousBytes {
                    self.reclaimBackgroundJobToForeground(sessionID: sessionID, jobID: jobID)
                }
            }
        }
    }

    private func reclaimBackgroundJobToForeground(sessionID: UUID, jobID: String) {
        guard activeBackgroundJobIDs[sessionID] == jobID,
              let generation = sessionGenerations[sessionID]
        else { return }
        foregroundReclaimGenerations[sessionID] = generation
        BackgroundLLMManager.shared.cancel(jobID: jobID)
    }

    private func handleContinuedProcessingExpired() {
        guard isAppInBackground, !runningSessionIDs.isEmpty else { return }
        // Do NOT prematurely cancel an actively streaming socket just because
        // BGContinuedProcessingTask expired; acquire a fresh ~30s UIApplication
        // background-task grace window and let the watcher hand off to
        // BackgroundLLMManager only when remaining time is actually <= 7s.
        beginBackgroundRun()
        startBackgroundHandoffWatcherIfNeeded()
        let remaining = UIApplication.shared.backgroundTimeRemaining
        if remaining.isFinite && remaining <= 7.0 {
            triggerBackgroundHandoffForActiveForegroundSessions()
        }
    }

    private func startBackgroundHandoffWatcherIfNeeded() {
        guard isAppInBackground, !runningSessionIDs.isEmpty, backgroundHandoffWatcher == nil else { return }
        backgroundHandoffWatcher = Task { @MainActor [weak self] in
            defer { self?.backgroundHandoffWatcher = nil }
            while let self, self.isAppInBackground, !self.runningSessionIDs.isEmpty, !Task.isCancelled {
                // On iOS 26+, BGContinuedProcessingTask keeps the live foreground stream
                // running smoothly for minutes without cutting mid-sentence or triggering
                // nsurlsessiond's background discretionary deferral.
                if ContinuedTurnCoordinator.shared.isContinuedProcessingActive {
                    try? await Task.sleep(for: .milliseconds(500))
                    continue
                }
                let remaining = UIApplication.shared.backgroundTimeRemaining
                // Hand off with ~7s of runway left so OAuth token refresh, body staging,
                // and `URLSessionUploadTask.resume()` finish cleanly before iOS suspends.
                if remaining.isFinite && remaining <= 7.0 {
                    self.triggerBackgroundHandoffForActiveForegroundSessions()
                    return
                }
                try? await Task.sleep(for: .milliseconds(400))
            }
        }
    }

    private func triggerBackgroundHandoffForActiveForegroundSessions() {
        for sessionID in runningSessionIDs {
            guard activeBackgroundJobIDs[sessionID] == nil,
                  let streamTask = foregroundStreamTasks[sessionID],
                  let generation = sessionGenerations[sessionID]
            else { continue }
            handoffRequestedGenerations[sessionID] = generation
            streamTask.cancel()
        }
    }

    private func finalizeBackgroundJobIfNeeded(for sessionID: UUID) {
        if let jobID = pendingFinalizationJobIDs.removeValue(forKey: sessionID) {
            BackgroundLLMManager.shared.markJobFinalized(jobID)
        }
    }

    private func releaseBackgroundAssertionIfHandedOff() {
        guard isAppInBackground, !draftBusy, foregroundStreamTasks.isEmpty, !activeBackgroundJobIDs.isEmpty else { return }
        endBackgroundRun()
    }

    private func ingestPendingBackgroundCompletions() {
        guard !historyLoadBlocked else { return }
        let completions = BackgroundLLMManager.shared.drainPendingCompletions()
        guard !completions.isEmpty else { return }
        var changed = false
        for item in completions {
            guard let sIdx = sessions.firstIndex(where: { $0.id == item.sessionID }) else { continue }
            if let last = sessions[sIdx].messages.last,
               last.role == .assistant,
               last.text == item.text {
                continue
            }
            streamingTexts.removeValue(forKey: item.sessionID)
            sessionTransientStatuses.removeValue(forKey: item.sessionID)
            sessions[sIdx].messages.append(
                LocalMessage(
                    role: .assistant,
                    text: item.text,
                    images: item.generatedImages,
                    files: item.writtenFiles,
                    createdAt: Date()
                )
            )
            sessions[sIdx].updated = Date(timeIntervalSince1970: item.completedAt)
            markSessionDirty(item.sessionID)
            changed = true
        }
        if changed {
            persist()
            scheduleChatSync(delayMs: 800)
        }
    }

    private func beginBackgroundRun() {
        guard backgroundTaskID == .invalid else { return }
        backgroundTaskID = UIApplication.shared.beginBackgroundTask(withName: "miao.local.turn") { [weak self] in
            Task { @MainActor [weak self] in
                guard let self else { return }
                // If iOS 26+ BGContinuedProcessingTask is actively keeping the app alive,
                // the ~30s UIApplication background assertion expiring must NOT cancel
                // our healthy live SSE stream!
                if ContinuedTurnCoordinator.shared.isContinuedProcessingActive {
                    self.endBackgroundRun()
                    return
                }
                let hadForegroundStreams = !self.foregroundStreamTasks.isEmpty
                self.triggerBackgroundHandoffForActiveForegroundSessions()
                if hadForegroundStreams {
                    // Give `completeInBackground` a brief window to stage the body file
                    // and call `task.resume()` (which calls `releaseBackgroundAssertionIfHandedOff`),
                    // while still ending the assertion before iOS's hard termination cutoff.
                    try? await Task.sleep(for: .milliseconds(1500))
                }
                self.endBackgroundRun()
            }
        }
    }

    private func endBackgroundRunIfIdle() {
        guard runningSessionIDs.isEmpty && !draftBusy else { return }
        backgroundHandoffWatcher?.cancel()
        backgroundHandoffWatcher = nil
        foregroundReclaimTask?.cancel()
        foregroundReclaimTask = nil
        endBackgroundRun()
    }

    private func endBackgroundRun() {
        guard backgroundTaskID != .invalid else { return }
        let id = backgroundTaskID
        backgroundTaskID = .invalid
        UIApplication.shared.endBackgroundTask(id)
    }

    private func run(
        generation: Int,
        sessionID: UUID,
        initialContinuationPrefix: String? = nil,
        initialWrittenFiles: [String] = []
    ) async -> Bool {
        beginBackgroundRun()
        var turnWrittenFiles: [String] = initialWrittenFiles
        var turnGeneratedImages: [String] = []
        var lastToolSignature: String?
        var consecutiveRepeatCount = 0
        // The loop is bounded so a model that keeps asking for tools cannot spin forever.
        for step in 0..<16 {
            guard isActiveRun(generation: generation, sessionID: sessionID), !Task.isCancelled else { return false }
            do {
                let reply = try await completeWithRetry(
                    generation: generation,
                    sessionID: sessionID,
                    initialPrefix: step == 0 ? initialContinuationPrefix : nil,
                    writtenFiles: turnWrittenFiles,
                    generatedImages: turnGeneratedImages
                )
                guard isActiveRun(generation: generation, sessionID: sessionID), !Task.isCancelled else { return false }
                sessionTransientStatuses.removeValue(forKey: sessionID)
                if !reply.tools.isEmpty {
                    if !reply.text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                        clearStreamingDraft(for: sessionID)
                        if let sIdx = sessions.firstIndex(where: { $0.id == sessionID }) {
                            sessions[sIdx].messages.append(LocalMessage(role: .assistant, text: reply.text, createdAt: Date()))
                            sessions[sIdx].updated = Date()
                        }
                    } else {
                        clearStreamingDraft(for: sessionID)
                    }
                    for call in reply.tools {
                        guard isActiveRun(generation: generation, sessionID: sessionID), !Task.isCancelled else { return false }
                        let signature = "\(call.name)|\(call.arguments.trimmingCharacters(in: .whitespacesAndNewlines))"
                        if signature == lastToolSignature {
                            consecutiveRepeatCount += 1
                        } else {
                            lastToolSignature = signature
                            consecutiveRepeatCount = 1
                        }
                        if consecutiveRepeatCount >= 3 {
                            appendToolMessage(
                                LocalMessage(
                                    role: .tool,
                                    text: "你已连续多次用完全相同的参数调用 \(call.name) 且结果未变化，请不要再重复调用，请直接向用户说明情况或改用其他工具。",
                                    toolName: call.name,
                                    createdAt: Date()
                                ),
                                to: sessionID
                            )
                            persist()
                            continue
                        }
                        let outcome = try await perform(call, sessionID: sessionID)
                        for written in outcome.writtenPaths where !turnWrittenFiles.contains(written) {
                            turnWrittenFiles.append(written)
                        }
                        for img in outcome.generatedImages where turnGeneratedImages.count < 4 && !turnGeneratedImages.contains(img) {
                            turnGeneratedImages.append(img)
                        }
                    }
                } else {
                    clearStreamingDraft(for: sessionID)
                    if let sIdx = sessions.firstIndex(where: { $0.id == sessionID }) {
                        sessions[sIdx].messages.append(LocalMessage(role: .assistant, text: reply.text, images: turnGeneratedImages, files: turnWrittenFiles, createdAt: Date()))
                        sessions[sIdx].updated = Date()
                    }
                    persist()
                    return true
                }
            } catch {
                sessionTransientStatuses.removeValue(forKey: sessionID)
                // Swallow cancellation cleanly so tapping Stop never clobbers a newer turn
                // or leaves a stale error banner behind.
                if !isActiveRun(generation: generation, sessionID: sessionID) || Task.isCancelled || Self.isCancellationError(error) {
                    if isActiveRun(generation: generation, sessionID: sessionID) {
                        commitStreamingDraftIfNeeded(for: sessionID, files: turnWrittenFiles, images: turnGeneratedImages)
                    }
                    persist()
                    return false
                }
                let preservedPartial = commitStreamingDraftIfNeeded(for: sessionID, files: turnWrittenFiles, images: turnGeneratedImages)
                persist()
                sessionErrors[sessionID] = message(error, hasPartialReply: preservedPartial)
                return false
            }
        }
        if isActiveRun(generation: generation, sessionID: sessionID),
           let sIdx = sessions.firstIndex(where: { $0.id == sessionID }) {
            sessions[sIdx].messages.append(LocalMessage(role: .assistant, text: "（工具调用次数达到上限，先停在这里）", images: turnGeneratedImages, files: turnWrittenFiles, createdAt: Date()))
            sessions[sIdx].updated = Date()
            persist()
            return true
        }
        return false
    }

    private struct ToolCall: Sendable { let id: String; let name: String; let arguments: String }
    private struct Reply: Sendable { let text: String; let tools: [ToolCall]; let streamed: Bool }

    private static func isCancellationError(_ error: Error) -> Bool {
        if error is CancellationError { return true }
        if let urlError = error as? URLError, urlError.code == .cancelled { return true }
        let nsError = error as NSError
        return nsError.domain == NSURLErrorDomain && nsError.code == NSURLErrorCancelled
    }

    /// Merges a resumed continuation chunk onto an already-streamed prefix,
    /// stripping any overlapping suffix/prefix repeated by the model at the cutoff.
    nonisolated static func mergeContinuation(prefix: String, continuation: String) -> String {
        guard !prefix.isEmpty else { return continuation }
        guard !continuation.isEmpty else { return prefix }

        let prefixChars = Array(prefix)
        let contChars = Array(continuation)
        let maxCheck = min(prefixChars.count, contChars.count, 160)

        if maxCheck >= 2 {
            for overlap in stride(from: maxCheck, through: 2, by: -1) {
                if prefixChars[(prefixChars.count - overlap)...].elementsEqual(contChars[..<overlap]) {
                    return prefix + String(contChars[overlap...])
                }
            }
        }

        var leadingTrim = 0
        while leadingTrim < contChars.count && leadingTrim < 4,
              contChars[leadingTrim] == "\n" || contChars[leadingTrim] == "\r" || contChars[leadingTrim] == " " {
            leadingTrim += 1
        }
        if leadingTrim > 0 {
            let trimmedMax = min(prefixChars.count, contChars.count - leadingTrim, 160)
            if trimmedMax >= 4 {
                for overlap in stride(from: trimmedMax, through: 4, by: -1) {
                    if prefixChars[(prefixChars.count - overlap)...].elementsEqual(contChars[leadingTrim..<(leadingTrim + overlap)]) {
                        return prefix + String(contChars[(leadingTrim + overlap)...])
                    }
                }
            }
        }

        return prefix + continuation
    }

    private static func continuationInstruction(for prefix: String) -> String {
        let tail = String(prefix.suffix(80))
        return """
        刚才的输出因网络中断停在了以下内容末尾：
        「\(tail)」
        请紧接着最后一个字无缝续写剩余内容。不要重复已经写过的任何字，不要加任何说明、道歉或开头语，直接从断点处继续输出。
        """
    }

    private func completeWithRetry(
        generation: Int,
        sessionID: UUID,
        initialPrefix: String? = nil,
        writtenFiles: [String] = [],
        generatedImages: [String] = []
    ) async throws -> Reply {
        let maxPreTokenAttempts = 6
        let maxAutoContinuations = 12
        let maxContinuationRetries = 5

        var accumulatedPrefix = initialPrefix ?? ""
        var preTokenAttempts = 0
        var continuationCount = 0
        var continuationRetries = 0
        var useFreshConnection = !accumulatedPrefix.isEmpty
        var pendingBackgroundHandoff = false

        while true {
            guard isActiveRun(generation: generation, sessionID: sessionID), !Task.isCancelled else { throw CancellationError() }
            let beforeCount = sessions.first(where: { $0.id == sessionID })?.messages.count ?? 0
            let remainingBg = UIApplication.shared.backgroundTimeRemaining
            let lowBackgroundTime = isAppInBackground
                && !ContinuedTurnCoordinator.shared.isContinuedProcessingActive
                && remainingBg.isFinite
                && remainingBg <= 8.0
            let shouldUseBackground = pendingBackgroundHandoff
                || handoffRequestedGenerations[sessionID] == generation
                || lowBackgroundTime
            do {
                if shouldUseBackground {
                    pendingBackgroundHandoff = false
                    handoffRequestedGenerations.removeValue(forKey: sessionID)
                    sessionTransientStatuses[sessionID] = "正在后台继续生成…"
                    ContinuedTurnCoordinator.shared.markBackgrounded(
                        sessionID: sessionID,
                        charCount: accumulatedPrefix.count
                    )
                    return try await completeInBackground(
                        generation: generation,
                        sessionID: sessionID,
                        continuationPrefix: accumulatedPrefix.isEmpty ? nil : accumulatedPrefix,
                        writtenFiles: writtenFiles,
                        generatedImages: generatedImages
                    )
                }
                let prefixSnapshot = accumulatedPrefix.isEmpty ? nil : accumulatedPrefix
                let freshSnapshot = useFreshConnection
                let streamTask = Task<Reply, Error> { @MainActor [weak self] in
                    guard let self else { throw CancellationError() }
                    return try await self.complete(
                        generation: generation,
                        sessionID: sessionID,
                        continuationPrefix: prefixSnapshot,
                        freshConnection: freshSnapshot
                    )
                }
                foregroundStreamTasks[sessionID] = streamTask
                defer {
                    if foregroundStreamTasks[sessionID] == streamTask {
                        foregroundStreamTasks.removeValue(forKey: sessionID)
                    }
                }
                return try await withTaskCancellationHandler {
                    try await streamTask.value
                } onCancel: {
                    streamTask.cancel()
                }
            } catch {
                if foregroundReclaimGenerations[sessionID] == generation,
                   isActiveRun(generation: generation, sessionID: sessionID),
                   !Task.isCancelled {
                    foregroundReclaimGenerations.removeValue(forKey: sessionID)
                    let latestPartial = streamingTexts[sessionID] ?? accumulatedPrefix
                    if !latestPartial.isEmpty {
                        accumulatedPrefix = latestPartial
                    }
                    sessionTransientStatuses[sessionID] = "正在继续生成…"
                    useFreshConnection = true
                    continue
                }
                if handoffRequestedGenerations[sessionID] == generation,
                   isActiveRun(generation: generation, sessionID: sessionID),
                   !Task.isCancelled {
                    handoffRequestedGenerations.removeValue(forKey: sessionID)
                    let latestPartial = streamingTexts[sessionID] ?? accumulatedPrefix
                    if !latestPartial.isEmpty {
                        accumulatedPrefix = latestPartial
                    }
                    // Guarantee the next loop iteration enters `completeInBackground`
                    // even if `beginBackgroundTask` already ended and `backgroundTimeRemaining`
                    // flipped to `.greatestFiniteMagnitude`.
                    pendingBackgroundHandoff = true
                    useFreshConnection = true
                    continue
                }
                let currentCount = sessions.first(where: { $0.id == sessionID })?.messages.count ?? 0
                guard isActiveRun(generation: generation, sessionID: sessionID),
                      !Task.isCancelled,
                      !Self.isCancellationError(error),
                      currentCount == beforeCount,
                      Self.isRetryableError(error)
                else {
                    throw error
                }

                let latestPartial = streamingTexts[sessionID] ?? accumulatedPrefix
                if latestPartial.isEmpty {
                    preTokenAttempts += 1
                    guard preTokenAttempts < maxPreTokenAttempts else { throw error }
                    useFreshConnection = true
                    sessionTransientStatuses[sessionID] = "网络波动，正在新建连接重试（\(preTokenAttempts + 1)/\(maxPreTokenAttempts)）…"
                    let delayMs = preTokenAttempts == 1 ? 800 : (preTokenAttempts == 2 ? 1800 : 3000)
                    try await Task.sleep(for: .milliseconds(delayMs))
                } else {
                    if latestPartial.count > accumulatedPrefix.count {
                        // Forward progress was made before the socket dropped; advance the cutoff
                        // and seamlessly continue from the exact last character received.
                        accumulatedPrefix = latestPartial
                        continuationCount += 1
                        continuationRetries = 0
                        guard continuationCount <= maxAutoContinuations else { throw error }
                    } else {
                        continuationRetries += 1
                        guard continuationRetries <= maxContinuationRetries else { throw error }
                    }
                    useFreshConnection = true
                    sessionTransientStatuses[sessionID] = "网络波动，正在从断点无缝续写…"
                    let delayMs = continuationRetries <= 1 ? 1500 : 3500
                    try await Task.sleep(for: .milliseconds(delayMs))
                }
            }
        }
    }

    private static func isRetryableError(_ error: Error) -> Bool {
        if let urlError = error as? URLError {
            switch urlError.code {
            case .timedOut, .networkConnectionLost, .notConnectedToInternet,
                 .cannotConnectToHost, .cannotFindHost, .dnsLookupFailed,
                 .secureConnectionFailed, .dataNotAllowed, .cannotParseResponse,
                 .backgroundSessionWasDisconnected, .callIsActive:
                return true
            default:
                return false
            }
        }
        let nsError = error as NSError
        if nsError.domain == NSURLErrorDomain {
            let retryableCodes: Set<Int> = [
                NSURLErrorTimedOut,
                NSURLErrorNetworkConnectionLost,
                NSURLErrorNotConnectedToInternet,
                NSURLErrorCannotConnectToHost,
                NSURLErrorCannotFindHost,
                NSURLErrorDNSLookupFailed,
                NSURLErrorSecureConnectionFailed,
                NSURLErrorDataNotAllowed,
                NSURLErrorCannotParseResponse,
                NSURLErrorBackgroundSessionWasDisconnected,
                NSURLErrorCallIsActive,
            ]
            if retryableCodes.contains(nsError.code) {
                return true
            }
        }
        if nsError.domain == NSPOSIXErrorDomain {
            let retryablePosix: Set<Int32> = [
                POSIXErrorCode.ECONNRESET.rawValue,
                POSIXErrorCode.EPIPE.rawValue,
                POSIXErrorCode.ETIMEDOUT.rawValue,
                POSIXErrorCode.ECONNABORTED.rawValue,
                POSIXErrorCode.ENETDOWN.rawValue,
                POSIXErrorCode.ENETRESET.rawValue,
                POSIXErrorCode.ENETUNREACH.rawValue,
                POSIXErrorCode.EHOSTUNREACH.rawValue,
                POSIXErrorCode.ENOTCONN.rawValue,
                POSIXErrorCode.ESHUTDOWN.rawValue,
            ]
            if retryablePosix.contains(Int32(nsError.code)) {
                return true
            }
        }
        if case let LocalAgentError.provider(status, _) = error {
            return [408, 502, 503, 504, 520, 522, 524].contains(status)
        }
        return false
    }

    private func flushStreamedAssistantText(_ text: String, streamed: inout Bool, generation: Int, sessionID: UUID) {
        guard isActiveRun(generation: generation, sessionID: sessionID) else { return }
        if sessionTransientStatuses[sessionID] != nil {
            sessionTransientStatuses.removeValue(forKey: sessionID)
        }
        streamingTexts[sessionID] = text
        streamed = true
        ContinuedTurnCoordinator.shared.updateProgress(sessionID: sessionID, charCount: text.count)
    }

    private func buildChatCompletionsRequest(
        _ active: LocalProvider,
        sessionID: UUID,
        continuationPrefix: String?
    ) throws -> (request: URLRequest, bodyData: Data) {
        var request = URLRequest(url: try endpoint(for: active))
        request.httpMethod = "POST"
        request.setValue("application/json", forHTTPHeaderField: "content-type")
        request.setValue("text/event-stream", forHTTPHeaderField: "accept")
        request.setValue("no-cache", forHTTPHeaderField: "cache-control")
        request.setValue("Bearer \(active.apiKey)", forHTTPHeaderField: "authorization")
        if active.authKind == .githubCopilotOAuth {
            request.setValue("2026-06-01", forHTTPHeaderField: "X-GitHub-Api-Version")
            request.setValue("miao/ios", forHTTPHeaderField: "User-Agent")
            request.setValue("conversation-edits", forHTTPHeaderField: "Openai-Intent")
        } else if active.authKind == .commandCodeOAuth {
            request.setValue(LocalOAuthClient.commandCodeCLIVersion, forHTTPHeaderField: "x-command-code-version")
        }
        request.timeoutInterval = 900
        var chatBody: [String: Any] = [
            "model": active.model,
            "messages": wireMessages(for: sessionID, continuationPrefix: continuationPrefix),
            "tools": toolDefinitions(),
            "stream": true,
        ]
        applyReasoningParameters(to: &chatBody, for: active)
        let tier = active.serviceTier.trimmingCharacters(in: .whitespacesAndNewlines)
        if !tier.isEmpty && supportsServiceTier(for: active) {
            chatBody["service_tier"] = tier
        }
        let bodyData = try JSONSerialization.data(withJSONObject: chatBody)
        return (request, bodyData)
    }

    private func buildOpenAIResponsesRequest(
        _ active: LocalProvider,
        sessionID: UUID,
        continuationPrefix: String?
    ) throws -> (request: URLRequest, bodyData: Data) {
        let base = active.baseURL.trimmingCharacters(in: .whitespacesAndNewlines)
        let targetString = base.hasSuffix("/responses")
            ? base
            : (base.isEmpty ? "https://chatgpt.com/backend-api/codex/responses" : "\(base.trimmingCharacters(in: CharacterSet(charactersIn: "/")))/responses")
        guard let url = URL(string: targetString) else { throw LocalAgentError.badEndpoint }

        var request = URLRequest(url: url)
        request.httpMethod = "POST"
        request.setValue("application/json", forHTTPHeaderField: "content-type")
        request.setValue("text/event-stream", forHTTPHeaderField: "accept")
        request.setValue("no-cache", forHTTPHeaderField: "cache-control")
        request.setValue("Bearer \(active.apiKey)", forHTTPHeaderField: "authorization")
        request.setValue("miao", forHTTPHeaderField: "originator")
        request.setValue("miao/ios", forHTTPHeaderField: "User-Agent")
        if !active.oauthAccountID.isEmpty {
            request.setValue(active.oauthAccountID, forHTTPHeaderField: "ChatGPT-Account-Id")
        }
        request.timeoutInterval = 900

        let responsesTools: [[String: Any]] = toolDefinitions().compactMap { item in
            guard let fn = item["function"] as? [String: Any],
                  let name = fn["name"] as? String else { return nil }
            return [
                "type": "function",
                "name": name,
                "description": fn["description"] as? String ?? "",
                "parameters": fn["parameters"] ?? ["type": "object", "properties": [:]],
            ]
        }

        let sessionMessages = sessions.first(where: { $0.id == sessionID })?.messages ?? []
        var inputItems: [[String: Any]] = sessionMessages.map { msg in
            switch msg.role {
            case .user:
                let wireText = msg.wireText
                let wireImages = msg.allWireImages
                if wireImages.isEmpty {
                    return ["role": "user", "content": [["type": "input_text", "text": wireText]]]
                }
                var content: [[String: Any]] = [["type": "input_text", "text": wireText]]
                for image in wireImages {
                    content.append(["type": "input_image", "image_url": "data:image/jpeg;base64,\(image)"])
                }
                return ["role": "user", "content": content]
            case .assistant:
                return ["role": "assistant", "content": [["type": "output_text", "text": msg.text]]]
            case .tool:
                return ["role": "user", "content": [["type": "input_text", "text": "[\(msg.toolName ?? "tool")] \(msg.text)"]]]
            }
        }
        if let prefix = continuationPrefix, !prefix.isEmpty {
            inputItems.append(["role": "assistant", "content": [["type": "output_text", "text": prefix]]])
            inputItems.append(["role": "user", "content": [["type": "input_text", "text": Self.continuationInstruction(for: prefix)]]])
        }

        var responsesBody: [String: Any] = [
            "model": active.model,
            "instructions": systemPromptText(),
            "input": inputItems,
            "tools": responsesTools,
            "store": false,
            "stream": true,
        ]
        let effort = effectiveReasoningEffort(for: active)
        if !effort.isEmpty {
            responsesBody["reasoning"] = ["effort": effort]
        }
        let tier = active.serviceTier.trimmingCharacters(in: .whitespacesAndNewlines)
        if !tier.isEmpty {
            responsesBody["service_tier"] = tier
        }
        let bodyData = try JSONSerialization.data(withJSONObject: responsesBody)
        return (request, bodyData)
    }

    private func completeInBackground(
        generation: Int,
        sessionID: UUID,
        continuationPrefix: String?,
        writtenFiles: [String],
        generatedImages: [String]
    ) async throws -> Reply {
        var active = provider
        let apiFormat: BackgroundLLMJob.APIFormat
        if active.authKind == .openaiOAuth {
            active = try await ensureFreshOpenAIToken(for: active.id, force: false)
            apiFormat = .openaiResponses
        } else {
            apiFormat = .chatCompletions
        }

        do {
            return try await runSingleBackgroundCompletion(
                active: active,
                apiFormat: apiFormat,
                generation: generation,
                sessionID: sessionID,
                continuationPrefix: continuationPrefix,
                writtenFiles: writtenFiles,
                generatedImages: generatedImages
            )
        } catch let LocalAgentError.provider(status, _) where status == 401 && active.authKind == .openaiOAuth && !active.oauthRefreshToken.isEmpty {
            let refreshed = try await ensureFreshOpenAIToken(for: active.id, force: true)
            return try await runSingleBackgroundCompletion(
                active: refreshed,
                apiFormat: .openaiResponses,
                generation: generation,
                sessionID: sessionID,
                continuationPrefix: continuationPrefix,
                writtenFiles: writtenFiles,
                generatedImages: generatedImages
            )
        }
    }

    private func runSingleBackgroundCompletion(
        active: LocalProvider,
        apiFormat: BackgroundLLMJob.APIFormat,
        generation: Int,
        sessionID: UUID,
        continuationPrefix: String?,
        writtenFiles: [String],
        generatedImages: [String]
    ) async throws -> Reply {
        let built: (request: URLRequest, bodyData: Data)
        switch apiFormat {
        case .chatCompletions:
            built = try buildChatCompletionsRequest(active, sessionID: sessionID, continuationPrefix: continuationPrefix)
        case .openaiResponses:
            built = try buildOpenAIResponsesRequest(active, sessionID: sessionID, continuationPrefix: continuationPrefix)
        }

        let jobID = UUID().uuidString
        let sessionTitle = sessions.first(where: { $0.id == sessionID })?.title ?? "Miao"
        finalizeBackgroundJobIfNeeded(for: sessionID)
        activeBackgroundJobIDs[sessionID] = jobID
        defer {
            if activeBackgroundJobIDs[sessionID] == jobID {
                activeBackgroundJobIDs.removeValue(forKey: sessionID)
            }
            pendingFinalizationJobIDs[sessionID] = jobID
        }

        let bgReply = try await BackgroundLLMManager.shared.run(
            jobID: jobID,
            request: built.request,
            bodyData: built.bodyData,
            sessionID: sessionID,
            sessionTitle: sessionTitle,
            generation: generation,
            apiFormat: apiFormat,
            continuationPrefix: continuationPrefix ?? "",
            writtenFiles: writtenFiles,
            generatedImages: generatedImages,
            onTaskResumed: { [weak self] in
                Task { @MainActor [weak self] in
                    self?.releaseBackgroundAssertionIfHandedOff()
                }
            },
            onPartialText: { [weak self] partial in
                Task { @MainActor [weak self] in
                    guard let self, self.isActiveRun(generation: generation, sessionID: sessionID) else { return }
                    var streamedFlag = true
                    self.flushStreamedAssistantText(partial, streamed: &streamedFlag, generation: generation, sessionID: sessionID)
                }
            }
        )

        let mappedTools = bgReply.tools.map { ToolCall(id: $0.id, name: $0.name, arguments: $0.arguments) }
        if !mappedTools.isEmpty {
            if bgReply.text.isEmpty, isActiveRun(generation: generation, sessionID: sessionID) {
                clearStreamingDraft(for: sessionID)
            }
            return Reply(text: bgReply.text, tools: mappedTools, streamed: false)
        }
        return Reply(
            text: bgReply.text.isEmpty ? "（模型没有返回内容）" : bgReply.text,
            tools: [],
            streamed: false
        )
    }

    /// Streams the provider response so text appears as it arrives, and folds
    /// indexed tool-call deltas back into ordered calls. Supports standard
    /// OpenAI `/chat/completions`, GitHub Copilot OAuth, ChatGPT OAuth Responses API,
    /// and Command Code OAuth.
    private func complete(
        generation: Int,
        sessionID: UUID,
        continuationPrefix: String? = nil,
        freshConnection: Bool = false
    ) async throws -> Reply {
        var active = provider
        if active.authKind == .openaiOAuth {
            active = try await ensureFreshOpenAIToken(for: active.id, force: false)
            do {
                return try await completeOpenAIResponses(
                    active,
                    generation: generation,
                    sessionID: sessionID,
                    continuationPrefix: continuationPrefix,
                    freshConnection: freshConnection
                )
            } catch let LocalAgentError.provider(status, _) where status == 401 && !active.oauthRefreshToken.isEmpty {
                // Access token was rejected early; force one serialized refresh and retry on a fresh socket.
                let refreshed = try await ensureFreshOpenAIToken(for: active.id, force: true)
                return try await completeOpenAIResponses(
                    refreshed,
                    generation: generation,
                    sessionID: sessionID,
                    continuationPrefix: continuationPrefix,
                    freshConnection: true
                )
            }
        }

        let built = try buildChatCompletionsRequest(active, sessionID: sessionID, continuationPrefix: continuationPrefix)
        var request = built.request
        request.httpBody = built.bodyData
        let activeSession: URLSession = freshConnection
            ? URLSession(configuration: Self.makeStreamingConfiguration(ephemeral: true))
            : streamingSession
        defer {
            if freshConnection {
                activeSession.finishTasksAndInvalidate()
            }
        }
        let (bytes, response) = try await activeSession.bytes(for: request)
        guard let status = (response as? HTTPURLResponse)?.statusCode else { throw LocalAgentError.badResponse }
        guard (200..<300).contains(status) else {
            let body = try await bytes.reduce(into: Data()) { $0.append($1) }
            throw LocalAgentError.provider(status, String(decoding: body.prefix(400), as: UTF8.self))
        }

        let prefix = continuationPrefix ?? ""
        var deltaText = ""
        var builders: [Int: (id: String?, name: String, arguments: String)] = [:]
        var streamed = false
        var sawFinishReason = false
        var sawDone = false
        var lastFlushAt: CFAbsoluteTime = 0
        var dirtyText = false
        let mergedText: (String) -> String = { delta in
            prefix.isEmpty ? delta : Self.mergeContinuation(prefix: prefix, continuation: delta)
        }

        do {
            for try await line in bytes.lines {
                if !isActiveRun(generation: generation, sessionID: sessionID) { break }
                if Task.isCancelled {
                    if dirtyText, !deltaText.isEmpty {
                        flushStreamedAssistantText(mergedText(deltaText), streamed: &streamed, generation: generation, sessionID: sessionID)
                    }
                    throw CancellationError()
                }
                guard line.hasPrefix("data:") else { continue }
                let payload = line.dropFirst(5).trimmingCharacters(in: .whitespaces)
                if payload == "[DONE]" {
                    sawDone = true
                    break
                }
                guard let object = try? JSONSerialization.jsonObject(with: Data(payload.utf8)) as? [String: Any],
                      let choices = object["choices"] as? [[String: Any]],
                      let first = choices.first
                else { continue }

                if let finish = first["finish_reason"] as? String, !finish.isEmpty {
                    sawFinishReason = true
                }
                if let delta = first["delta"] as? [String: Any] {
                    if let piece = delta["content"] as? String, !piece.isEmpty {
                        deltaText += piece
                        dirtyText = true
                        let now = CFAbsoluteTimeGetCurrent()
                        if !streamed || now - lastFlushAt >= 0.10 {
                            flushStreamedAssistantText(mergedText(deltaText), streamed: &streamed, generation: generation, sessionID: sessionID)
                            lastFlushAt = now
                            dirtyText = false
                        }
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
                }
            }
        } catch {
            if dirtyText, !deltaText.isEmpty {
                flushStreamedAssistantText(mergedText(deltaText), streamed: &streamed, generation: generation, sessionID: sessionID)
            }
            if (sawFinishReason || sawDone) && (!deltaText.isEmpty || !builders.isEmpty || !prefix.isEmpty) {
                // Stream already delivered finish_reason before the socket closed.
            } else {
                throw error
            }
        }

        if dirtyText, !deltaText.isEmpty {
            flushStreamedAssistantText(mergedText(deltaText), streamed: &streamed, generation: generation, sessionID: sessionID)
            dirtyText = false
        }
        if Task.isCancelled && !sawFinishReason && !sawDone {
            throw CancellationError()
        }
        if isActiveRun(generation: generation, sessionID: sessionID),
           !sawFinishReason, !sawDone, builders.isEmpty,
           (isAppInBackground || deltaText.isEmpty) {
            // Transport closed with premature EOF (e.g. iOS reclaiming foreground socket
            // when switching apps) before the model emitted finish_reason or [DONE].
            throw URLError(.networkConnectionLost)
        }

        let finalText = mergedText(deltaText)

        let tools: [ToolCall] = builders.keys.sorted().compactMap { index in
            guard let entry = builders[index], !entry.name.isEmpty else { return nil }
            let trimmedArgs = entry.arguments.trimmingCharacters(in: .whitespacesAndNewlines)
            return ToolCall(
                id: entry.id ?? UUID().uuidString,
                name: entry.name,
                arguments: trimmedArgs.isEmpty ? "{}" : trimmedArgs
            )
        }
        if !tools.isEmpty, finalText.isEmpty, streamed, isActiveRun(generation: generation, sessionID: sessionID) {
            // A turn that only calls a tool must not leave an empty streaming bubble behind.
            clearStreamingDraft(for: sessionID)
            streamed = false
        }
        if !tools.isEmpty {
            return Reply(text: finalText, tools: tools, streamed: streamed)
        }
        return Reply(text: finalText.isEmpty ? "（模型没有返回内容）" : finalText, tools: [], streamed: streamed)
    }

    private func completeOpenAIResponses(
        _ active: LocalProvider,
        generation: Int,
        sessionID: UUID,
        continuationPrefix: String? = nil,
        freshConnection: Bool = false
    ) async throws -> Reply {
        let built = try buildOpenAIResponsesRequest(active, sessionID: sessionID, continuationPrefix: continuationPrefix)
        var request = built.request
        request.httpBody = built.bodyData

        let activeSession: URLSession = freshConnection
            ? URLSession(configuration: Self.makeStreamingConfiguration(ephemeral: true))
            : streamingSession
        defer {
            if freshConnection {
                activeSession.finishTasksAndInvalidate()
            }
        }
        let (bytes, response) = try await activeSession.bytes(for: request)
        guard let status = (response as? HTTPURLResponse)?.statusCode else { throw LocalAgentError.badResponse }
        guard (200..<300).contains(status) else {
            let body = try await bytes.reduce(into: Data()) { $0.append($1) }
            throw LocalAgentError.provider(status, String(decoding: body.prefix(400), as: UTF8.self))
        }

        let prefix = continuationPrefix ?? ""
        var deltaText = ""
        var streamed = false
        var streamFinished = false
        var callOrder: [String] = []
        var callsByItemID: [String: (callID: String, name: String, arguments: String)] = [:]
        var lastFlushAt: CFAbsoluteTime = 0
        var dirtyText = false
        let mergedText: (String) -> String = { delta in
            prefix.isEmpty ? delta : Self.mergeContinuation(prefix: prefix, continuation: delta)
        }

        do {
            for try await line in bytes.lines {
                if !isActiveRun(generation: generation, sessionID: sessionID) { break }
                if Task.isCancelled {
                    if dirtyText, !deltaText.isEmpty {
                        flushStreamedAssistantText(mergedText(deltaText), streamed: &streamed, generation: generation, sessionID: sessionID)
                    }
                    throw CancellationError()
                }
                guard line.hasPrefix("data:") else { continue }
                let payload = line.dropFirst(5).trimmingCharacters(in: .whitespaces)
                if payload == "[DONE]" {
                    streamFinished = true
                    break
                }
                guard let event = try? JSONSerialization.jsonObject(with: Data(payload.utf8)) as? [String: Any],
                      let eventType = event["type"] as? String else { continue }

                switch eventType {
                case "response.output_text.delta":
                    if let delta = event["delta"] as? String, !delta.isEmpty {
                        deltaText += delta
                        dirtyText = true
                        let now = CFAbsoluteTimeGetCurrent()
                        if !streamed || now - lastFlushAt >= 0.10 {
                            flushStreamedAssistantText(mergedText(deltaText), streamed: &streamed, generation: generation, sessionID: sessionID)
                            lastFlushAt = now
                            dirtyText = false
                        }
                    }
                case "response.output_text.done":
                    if deltaText.isEmpty, let full = event["text"] as? String, !full.isEmpty {
                        deltaText = full
                        dirtyText = true
                    }
                case "response.in_progress", "response.reasoning_summary_text.delta", "response.reasoning_text.delta":
                    if deltaText.isEmpty, isActiveRun(generation: generation, sessionID: sessionID) {
                        sessionTransientStatuses[sessionID] = "正在深度思考…"
                    }
                case "response.output_item.added":
                    if let item = event["item"] as? [String: Any] {
                        let itemType = item["type"] as? String
                        if itemType == "reasoning", deltaText.isEmpty, isActiveRun(generation: generation, sessionID: sessionID) {
                            sessionTransientStatuses[sessionID] = "正在深度思考…"
                        } else if itemType == "function_call" {
                            let itemID = (item["id"] as? String) ?? (item["call_id"] as? String) ?? UUID().uuidString
                            let callID = (item["call_id"] as? String) ?? itemID
                            let name = item["name"] as? String ?? ""
                            let args = item["arguments"] as? String ?? ""
                            if callsByItemID[itemID] == nil { callOrder.append(itemID) }
                            callsByItemID[itemID] = (callID: callID, name: name, arguments: args)
                        }
                    }
                case "response.function_call_arguments.delta":
                    if let itemID = event["item_id"] as? String,
                       let delta = event["delta"] as? String {
                        var entry = callsByItemID[itemID] ?? (callID: itemID, name: "", arguments: "")
                        if callsByItemID[itemID] == nil { callOrder.append(itemID) }
                        entry.arguments += delta
                        callsByItemID[itemID] = entry
                    }
                case "response.output_item.done":
                    if let item = event["item"] as? [String: Any],
                       item["type"] as? String == "function_call" {
                        let itemID = (item["id"] as? String) ?? (item["call_id"] as? String) ?? UUID().uuidString
                        let callID = (item["call_id"] as? String) ?? itemID
                        let name = item["name"] as? String ?? callsByItemID[itemID]?.name ?? ""
                        let args = item["arguments"] as? String ?? callsByItemID[itemID]?.arguments ?? "{}"
                        if callsByItemID[itemID] == nil { callOrder.append(itemID) }
                        callsByItemID[itemID] = (callID: callID, name: name, arguments: args)
                    }
                case "response.completed", "response.done", "response.incomplete":
                    if deltaText.isEmpty,
                       let resp = event["response"] as? [String: Any],
                       let output = resp["output"] as? [[String: Any]] {
                        let fallback = output.compactMap { item -> String? in
                            guard let content = item["content"] as? [[String: Any]] else { return nil }
                            let parts = content.compactMap { $0["text"] as? String }
                            return parts.isEmpty ? nil : parts.joined()
                        }.joined(separator: "\n")
                        if !fallback.isEmpty {
                            deltaText = fallback
                            dirtyText = true
                        }
                    }
                    streamFinished = true
                case "response.failed", "error":
                    let errObj = (event["response"] as? [String: Any])?["error"] as? [String: Any]
                        ?? event["error"] as? [String: Any]
                    let msg = (errObj?["message"] as? String)
                        ?? (event["message"] as? String)
                        ?? "ChatGPT 返回异常"
                    throw LocalAgentError.provider(500, msg)
                default:
                    break
                }
                if streamFinished { break }
            }
        } catch {
            if dirtyText, !deltaText.isEmpty {
                flushStreamedAssistantText(mergedText(deltaText), streamed: &streamed, generation: generation, sessionID: sessionID)
            }
            if streamFinished {
                // Terminal event already arrived before transport closed.
            } else {
                throw error
            }
        }

        if dirtyText, !deltaText.isEmpty {
            flushStreamedAssistantText(mergedText(deltaText), streamed: &streamed, generation: generation, sessionID: sessionID)
            dirtyText = false
        }
        if Task.isCancelled && !streamFinished {
            throw CancellationError()
        }
        if isActiveRun(generation: generation, sessionID: sessionID),
           !streamFinished, callOrder.isEmpty {
            // Responses API SSE always terminates with response.completed/done/incomplete
            // or [DONE]. Exiting without it means the connection truncated prematurely.
            throw URLError(.networkConnectionLost)
        }

        let finalText = mergedText(deltaText)

        let tools: [ToolCall] = callOrder.compactMap { itemID in
            guard let entry = callsByItemID[itemID], !entry.name.isEmpty else { return nil }
            let trimmedArgs = entry.arguments.trimmingCharacters(in: .whitespacesAndNewlines)
            return ToolCall(id: entry.callID, name: entry.name, arguments: trimmedArgs.isEmpty ? "{}" : trimmedArgs)
        }
        if !tools.isEmpty, finalText.isEmpty, streamed, isActiveRun(generation: generation, sessionID: sessionID) {
            clearStreamingDraft(for: sessionID)
            streamed = false
        }
        if !tools.isEmpty {
            return Reply(text: finalText, tools: tools, streamed: streamed)
        }
        return Reply(text: finalText.isEmpty ? "（模型没有返回内容）" : finalText, tools: [], streamed: streamed)
    }

    private func endpoint(for active: LocalProvider) throws -> URL {
        let trimmed = active.baseURL.trimmingCharacters(in: .whitespacesAndNewlines)
        guard var url = URL(string: trimmed) else { throw LocalAgentError.badEndpoint }
        if !url.path.hasSuffix("/chat/completions") { url.appendPathComponent("chat/completions") }
        return url
    }

    private func systemPromptText() -> String {
        let formatter = DateFormatter()
        formatter.locale = Locale(identifier: "zh_CN")
        formatter.dateFormat = "yyyy-MM-dd HH:mm (EEEE)"
        let now = "\(formatter.string(from: Date())) [\(TimeZone.current.identifier)]"
        return """
        You are miao running inside the user's phone. Current local time: \(now). \
        You can search the internet with web_search for news and real-time information, fetch a \
        specific webpage with fetch_url, inspect/manage workspace files with list_files, read_file \
        (supports text, code, PDF with OCR fallback, DOCX, PPTX, and XLSX), write_file, rename_file, \
        delete_file, and create_zip, generate real binary Office and PDF files directly on the phone \
        with create_pptx (.pptx PowerPoint slides), create_docx (.docx Word documents), create_xlsx \
        (.xlsx Excel spreadsheets), and create_pdf (.pdf from text/Markdown AND/OR images), manipulate \
        PDFs natively with merge_pdf (combine PDFs and/or images), split_pdf (extract page ranges), \
        and pdf_to_images (export PDF pages as JPG/PNG images), and call ask_question when you want \
        the user to pick among options or clarify requirements via an interactive popup card. \
        Every user-attached image, video, and document is automatically saved under `uploads/` in \
        the workspace and its exact relative path is given in the message context (videos also have \
        keyframes extracted; scanned PDFs automatically run on-device OCR and page rendering). \
        When the user asks to put images into a PDF, call create_pdf with `path` and `images` \
        (the `uploads/...` paths, or `use_attached_images: true`). \
        You can also create visual images with two native tools: `generate_image` (calls the active \
        provider's `/images/generations` AI image model when supported) and `render_image` (renders rich \
        SVG or HTML/CSS markup natively on the phone into a crisp PNG image that appears inline in the \
        chat and syncs across devices). Whenever the user asks you to draw or generate an image, \
        illustration, icon, poster, card, diagram, or chart: prefer `render_image` directly for vector \
        art, diagrams, cards, posters, charts, and stylized illustrations (or fall back to `render_image` \
        if `generate_image` reports the provider does not support `/images/generations`). NEVER just \
        write raw `.svg` text without rendering when the user asks for an image — use `render_image` so \
        they see a real PNG picture inline! \
        Paths are relative to the workspace (for example `slides.pptx`, `report.docx`, `budget.xlsx`, \
        `summary.pdf`, or `bundle.zip`). Whenever the user asks for a PPT / PowerPoint, Word, Excel, \
        PDF, ZIP, or any downloadable file, ALWAYS call the corresponding creation tool directly \
        (NEVER write Python scripts to generate files) so the app immediately shows a native preview \
        and download card below your reply. Be concise. When you create or change a file, say \
        which file you created or changed.
        """
    }

    /// Phone photos are far larger than a model needs; shrink once, then keep
    /// the small copy so a Session file stays reasonable.
    nonisolated static func jpeg(_ image: UIImage, maxEdge: CGFloat = 1024, quality: CGFloat = 0.7) -> String? {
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
        return small.jpegData(compressionQuality: quality)?.base64EncodedString()
    }

    private struct PreparedAttachments: Sendable {
        let images: [String]
        let files: [String]
        let modelImages: [String]
        let context: String?
    }

    private nonisolated static func prepareAttachments(
        _ attachments: [ComposerAttachment],
        workspace: URL
    ) async -> PreparedAttachments {
        await Task.detached(priority: .userInitiated) {
            var userImages: [String] = []
            var savedFiles: [String] = []
            var modelImages: [String] = []
            var contextParts: [String] = []
            var remainingTextBudget = 48_000

            let imageLikeCount = attachments.filter { !$0.isVideo && $0.mimeType.hasPrefix("image/") }.count
            let imageMaxEdge: CGFloat = imageLikeCount > 6 ? 768 : 1024
            let imageQuality: CGFloat = imageLikeCount > 6 ? 0.65 : 0.72

            let uploadsDir = workspace.appendingPathComponent("uploads", isDirectory: true)
            try? FileManager.default.createDirectory(at: uploadsDir, withIntermediateDirectories: true)

            for item in attachments {
                defer {
                    if item.isTemporaryFile, let tmpURL = item.fileURL {
                        try? FileManager.default.removeItem(at: tmpURL)
                    }
                }

                // 1. Image attachment (photo picker or image file)
                // Always persist a full-resolution copy under workspace/uploads/ so tools like
                // create_pdf, merge_pdf, rename_file, and create_zip can operate on the original
                // images directly, while sending a compact JPEG copy to the vision model.
                if !item.isVideo && item.mimeType.hasPrefix("image/") {
                    var loadedImage: UIImage?
                    if !item.data.isEmpty {
                        loadedImage = UIImage(data: item.data)
                    } else if let url = item.fileURL {
                        let scoped = url.startAccessingSecurityScopedResource()
                        defer { if scoped { url.stopAccessingSecurityScopedResource() } }
                        if let raw = try? Data(contentsOf: url) {
                            loadedImage = UIImage(data: raw)
                        }
                    }
                    if let uiImage = loadedImage,
                       let encoded = Self.jpeg(uiImage, maxEdge: imageMaxEdge, quality: imageQuality) {
                        userImages.append(encoded)
                        let savedImage = Self.saveAttachmentToWorkspace(item, uploadsDir: uploadsDir)
                            ?? Self.saveUIImageToWorkspace(uiImage, suggestedName: item.name, uploadsDir: uploadsDir)
                        if let savedImage {
                            let sizeLabel = ByteCountFormatter.string(fromByteCount: savedImage.size, countStyle: .file)
                            let pxW = Int((uiImage.size.width * uiImage.scale).rounded())
                            let pxH = Int((uiImage.size.height * uiImage.scale).rounded())
                            contextParts.append(
                                "[附件图片: \(item.name) | 工作区路径: \(savedImage.relativePath) | 分辨率: \(pxW)×\(pxH) | 大小: \(sizeLabel)]"
                            )
                        }
                        continue
                    }
                }

                // Persist non-image (or unreadable image like SVG) attachment into workspace/uploads/
                let saved = Self.saveAttachmentToWorkspace(item, uploadsDir: uploadsDir)
                let sizeLabel = ByteCountFormatter.string(fromByteCount: saved?.size ?? item.byteSize, countStyle: .file)

                // 2. Video attachment: keep playable copy in workspace + sample keyframes for vision models
                if item.isVideo {
                    if let saved {
                        savedFiles.append(saved.relativePath)
                        let analysis = await Self.extractVideoAnalysis(url: saved.url, maxFrames: 4)
                        modelImages.append(contentsOf: analysis.frames)
                        var meta: [String] = [
                            "附件视频: \(item.name)",
                            "工作区路径: \(saved.relativePath)",
                            "大小: \(sizeLabel)",
                        ]
                        if let duration = analysis.durationSeconds, duration > 0 {
                            meta.append(String(format: "时长: %.1f秒", duration))
                        }
                        if let dims = analysis.dimensions {
                            meta.append("分辨率: \(Int(dims.width))×\(Int(dims.height))")
                        }
                        if !analysis.frames.isEmpty {
                            meta.append("已自动提取 \(analysis.frames.count) 张关键帧图片供查看")
                        }
                        contextParts.append("[\(meta.joined(separator: " | "))]")
                    } else {
                        contextParts.append("[附件视频: \(item.name) | 大小: \(sizeLabel)（读取失败）]")
                    }
                    continue
                }

                // 3. Document / code / binary file attachment
                if let saved {
                    savedFiles.append(saved.relativePath)
                    let ext = (item.name as NSString).pathExtension.lowercased()
                    var extractedText: String?
                    var scannedVisualNote = ""
                    if remainingTextBudget > 500 {
                        let perFileLimit = min(18_000, remainingTextBudget)
                        extractedText = Self.extractReadableText(from: saved.url, ext: ext, mimeType: item.mimeType, limit: perFileLimit)
                    }
                    // For scanned/image-only PDFs, also render up to 3 preview pages into modelImages
                    // so vision models can inspect stamps, signatures, tables, and layout directly.
                    if ext == "pdf", modelImages.count < 4, let pdf = PDFDocument(url: saved.url) {
                        let rawTextLen = Self.rawPDFTextLength(pdf, maxPages: 4)
                        if rawTextLen < max(30, min(pdf.pageCount, 4) * 15) {
                            let renderLimit = min(pdf.pageCount, min(3, 4 - modelImages.count))
                            var renderedCount = 0
                            for pageIdx in 0..<renderLimit {
                                if let page = pdf.page(at: pageIdx),
                                   let pageImg = Self.renderPDFPageImage(page, maxEdge: 1024),
                                   let encoded = Self.jpeg(pageImg, maxEdge: 1024, quality: 0.72) {
                                    modelImages.append(encoded)
                                    renderedCount += 1
                                }
                            }
                            if renderedCount > 0 {
                                scannedVisualNote = " | 扫描版 PDF（已自动 OCR 并渲染前 \(renderedCount) 页图片供查看）"
                            }
                        }
                    }
                    if let extractedText, !extractedText.isEmpty {
                        remainingTextBudget = max(0, remainingTextBudget - extractedText.count)
                        contextParts.append(
                            "[附件文件: \(item.name) | 工作区路径: \(saved.relativePath) | 类型: \(item.mimeType) | 大小: \(sizeLabel)\(scannedVisualNote)]\n<file_content>\n\(extractedText)\n</file_content>"
                        )
                    } else {
                        contextParts.append(
                            "[附件文件: \(item.name) | 工作区路径: \(saved.relativePath) | 类型: \(item.mimeType) | 大小: \(sizeLabel)\(scannedVisualNote)（已保存到工作区）]"
                        )
                    }
                } else {
                    contextParts.append("[附件文件: \(item.name) | 大小: \(sizeLabel)（读取失败）]")
                }
            }

            let joinedContext = contextParts.isEmpty ? nil : contextParts.joined(separator: "\n\n")
            return PreparedAttachments(
                images: userImages,
                files: savedFiles,
                modelImages: modelImages,
                context: joinedContext
            )
        }.value
    }

    private nonisolated static func saveAttachmentToWorkspace(
        _ item: ComposerAttachment,
        uploadsDir: URL
    ) -> (url: URL, relativePath: String, size: Int64)? {
        let sanitized = item.name
            .replacingOccurrences(of: "/", with: "_")
            .replacingOccurrences(of: ":", with: "_")
            .trimmingCharacters(in: .whitespacesAndNewlines)
        let baseName = sanitized.isEmpty ? "attachment.bin" : sanitized
        let uniqueName = "\(String(UUID().uuidString.prefix(8)))-\(baseName)"
        let destination = uploadsDir.appendingPathComponent(uniqueName)
        do {
            if let sourceURL = item.fileURL {
                let scoped = sourceURL.startAccessingSecurityScopedResource()
                defer { if scoped { sourceURL.stopAccessingSecurityScopedResource() } }
                if FileManager.default.fileExists(atPath: destination.path) {
                    try FileManager.default.removeItem(at: destination)
                }
                try FileManager.default.copyItem(at: sourceURL, to: destination)
            } else if !item.data.isEmpty {
                try item.data.write(to: destination, options: .atomic)
            } else {
                return nil
            }
            let attrs = try? FileManager.default.attributesOfItem(atPath: destination.path)
            let size = (attrs?[.size] as? Int64) ?? item.byteSize
            return (url: destination, relativePath: "uploads/\(uniqueName)", size: max(0, size))
        } catch {
            return nil
        }
    }

    private nonisolated static func saveUIImageToWorkspace(
        _ image: UIImage,
        suggestedName: String,
        uploadsDir: URL
    ) -> (url: URL, relativePath: String, size: Int64)? {
        guard let data = image.jpegData(compressionQuality: 0.92), !data.isEmpty else { return nil }
        var baseName = suggestedName
            .replacingOccurrences(of: "/", with: "_")
            .replacingOccurrences(of: ":", with: "_")
            .trimmingCharacters(in: .whitespacesAndNewlines)
        if baseName.isEmpty { baseName = "image.jpg" }
        if (baseName as NSString).pathExtension.isEmpty { baseName += ".jpg" }
        let uniqueName = "\(String(UUID().uuidString.prefix(8)))-\(baseName)"
        let destination = uploadsDir.appendingPathComponent(uniqueName)
        do {
            try data.write(to: destination, options: .atomic)
            return (url: destination, relativePath: "uploads/\(uniqueName)", size: Int64(data.count))
        } catch {
            return nil
        }
    }

    private nonisolated static func rawPDFTextLength(_ pdf: PDFDocument, maxPages: Int) -> Int {
        var total = 0
        for idx in 0..<min(pdf.pageCount, maxPages) {
            if let text = pdf.page(at: idx)?.string?.trimmingCharacters(in: .whitespacesAndNewlines) {
                total += text.count
            }
        }
        return total
    }

    private nonisolated static func renderPDFPageImage(_ page: PDFPage, maxEdge: CGFloat = 1600) -> UIImage? {
        let box = page.bounds(for: .mediaBox)
        guard box.width > 0, box.height > 0 else { return nil }
        let rotation = ((page.rotation % 360) + 360) % 360
        let orientedW = (rotation == 90 || rotation == 270) ? box.height : box.width
        let orientedH = (rotation == 90 || rotation == 270) ? box.width : box.height
        let longest = max(orientedW, orientedH)
        let scale = maxEdge / max(1, longest)
        let targetSize = CGSize(
            width: max(1, (orientedW * scale).rounded()),
            height: max(1, (orientedH * scale).rounded())
        )
        let thumb = page.thumbnail(of: targetSize, for: .mediaBox)
        let format = UIGraphicsImageRendererFormat()
        format.scale = 1
        format.opaque = true
        let renderer = UIGraphicsImageRenderer(size: targetSize, format: format)
        return renderer.image { ctx in
            UIColor.white.setFill()
            ctx.fill(CGRect(origin: .zero, size: targetSize))
            thumb.draw(in: CGRect(origin: .zero, size: targetSize))
        }
    }

    private nonisolated static func recognizeText(in cgImage: CGImage) -> String? {
        let request = VNRecognizeTextRequest()
        request.recognitionLevel = .accurate
        request.recognitionLanguages = ["zh-Hans", "zh-Hant", "en-US"]
        request.usesLanguageCorrection = true
        let handler = VNImageRequestHandler(cgImage: cgImage, options: [:])
        do {
            try handler.perform([request])
        } catch {
            return nil
        }
        guard let observations = request.results, !observations.isEmpty else { return nil }
        let lines = observations.compactMap { $0.topCandidates(1).first?.string }
        let joined = lines.joined(separator: "\n").trimmingCharacters(in: .whitespacesAndNewlines)
        return joined.isEmpty ? nil : joined
    }

    private nonisolated static func ocrPDFDocument(_ pdf: PDFDocument, maxPages: Int, limit: Int) -> String? {
        var output = ""
        let count = min(pdf.pageCount, maxPages)
        for pageIndex in 0..<count {
            guard let page = pdf.page(at: pageIndex),
                  let image = renderPDFPageImage(page, maxEdge: 1600),
                  let cgImage = image.cgImage,
                  let text = recognizeText(in: cgImage),
                  !text.isEmpty else { continue }
            let block = "--- 第 \(pageIndex + 1) 页（OCR）---\n\(text)\n\n"
            if output.count + block.count > limit {
                let remain = max(0, limit - output.count)
                if remain > 0 { output += String(block.prefix(remain)) + "\n…（已截断）" }
                break
            }
            output += block
        }
        if pdf.pageCount > count && !output.isEmpty {
            output += "（该 PDF 共 \(pdf.pageCount) 页，已对前 \(count) 页执行本地 OCR）"
        }
        let trimmed = output.trimmingCharacters(in: .whitespacesAndNewlines)
        return trimmed.isEmpty ? nil : trimmed
    }

    private nonisolated static func extractVideoAnalysis(
        url: URL,
        maxFrames: Int
    ) async -> (durationSeconds: Double?, dimensions: CGSize?, frames: [String]) {
        let asset = AVURLAsset(url: url)
        let durationTime = try? await asset.load(.duration)
        let seconds: Double? = {
            guard let durationTime else { return nil }
            let val = CMTimeGetSeconds(durationTime)
            return val.isFinite && val > 0 ? val : nil
        }()
        var dims: CGSize?
        if let tracks = try? await asset.loadTracks(withMediaType: .video),
           let track = tracks.first,
           let natural = try? await track.load(.naturalSize),
           let transform = try? await track.load(.preferredTransform) {
            let applied = natural.applying(transform)
            dims = CGSize(width: abs(applied.width), height: abs(applied.height))
        }

        let generator = AVAssetImageGenerator(asset: asset)
        generator.appliesPreferredTrackTransform = true
        generator.maximumSize = CGSize(width: 768, height: 768)
        generator.requestedTimeToleranceBefore = CMTime(seconds: 0.5, preferredTimescale: 600)
        generator.requestedTimeToleranceAfter = CMTime(seconds: 0.5, preferredTimescale: 600)

        let samplePoints: [Double]
        if let seconds, seconds > 0.6 {
            let ratios = maxFrames >= 4 ? [0.10, 0.35, 0.65, 0.90] : [0.2, 0.8]
            samplePoints = ratios.map { seconds * $0 }
        } else {
            samplePoints = [0]
        }

        var frames: [String] = []
        for point in samplePoints {
            let cm = CMTime(seconds: point, preferredTimescale: 600)
            if let result = try? await generator.image(at: cm) {
                let uiImage = UIImage(cgImage: result.image)
                if let encoded = Self.jpeg(uiImage, maxEdge: 768, quality: 0.65) {
                    frames.append(encoded)
                }
            }
        }
        return (seconds, dims, frames)
    }

    private nonisolated static func extractReadableText(
        from url: URL,
        ext: String,
        mimeType: String,
        limit: Int
    ) -> String? {
        if ext == "pdf" {
            guard let pdf = PDFDocument(url: url) else { return nil }
            var output = ""
            for pageIndex in 0..<pdf.pageCount {
                guard let pageText = pdf.page(at: pageIndex)?.string?
                    .trimmingCharacters(in: .whitespacesAndNewlines),
                      !pageText.isEmpty else { continue }
                let block = "--- 第 \(pageIndex + 1) 页 ---\n\(pageText)\n\n"
                if output.count + block.count > limit {
                    let remain = max(0, limit - output.count)
                    if remain > 0 { output += String(block.prefix(remain)) + "\n…（已截断）" }
                    break
                }
                output += block
            }
            let trimmed = output.trimmingCharacters(in: .whitespacesAndNewlines)
            if trimmed.count < max(30, min(pdf.pageCount, 4) * 15),
               let ocrText = Self.ocrPDFDocument(pdf, maxPages: 8, limit: limit),
               ocrText.count > trimmed.count {
                return ocrText
            }
            return trimmed
        }

        if ext == "docx" || ext == "pptx" || ext == "xlsx" {
            if let extracted = Self.extractOOXMLText(from: url, ext: ext, limit: limit), !extracted.isEmpty {
                return extracted
            }
            return nil
        }

        let textExtensions: Set<String> = [
            "txt", "md", "markdown", "json", "jsonl", "csv", "tsv", "xml", "yaml", "yml",
            "toml", "ini", "cfg", "conf", "log", "html", "htm", "css", "js", "jsx", "ts", "tsx",
            "swift", "py", "rs", "go", "java", "kt", "kts", "c", "cc", "cpp", "cxx", "h", "hpp",
            "m", "mm", "sh", "bash", "zsh", "fish", "sql", "rb", "php", "r", "tex", "svg",
            "env", "gitignore", "dockerfile", "makefile", "gradle", "plist", "srt", "vtt",
        ]
        let isLikelyText = textExtensions.contains(ext)
            || mimeType.hasPrefix("text/")
            || mimeType.contains("json")
            || mimeType.contains("xml")
            || mimeType.contains("javascript")

        guard let attrs = try? FileManager.default.attributesOfItem(atPath: url.path),
              let fileSize = attrs[.size] as? Int64,
              fileSize > 0,
              fileSize <= 4 * 1024 * 1024,
              let data = try? Data(contentsOf: url)
        else { return nil }

        let probe = data.prefix(2048)
        let containsNul = probe.contains(0)
        guard isLikelyText || !containsNul else { return nil }
        guard let decoded = String(data: data.prefix(256_000), encoding: .utf8) else { return nil }
        let trimmed = decoded.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return nil }
        if trimmed.count > limit {
            return String(trimmed.prefix(limit)) + "\n…（已截断）"
        }
        return trimmed
    }

    private nonisolated static func extractOOXMLText(from url: URL, ext: String, limit: Int) -> String? {
        guard let attrs = try? FileManager.default.attributesOfItem(atPath: url.path),
              let fileSize = attrs[.size] as? Int64,
              fileSize > 0, fileSize <= 25 * 1024 * 1024,
              let archive = try? Data(contentsOf: url)
        else { return nil }

        let entries = Self.readZIPEntries(from: archive)
        guard !entries.isEmpty else { return nil }

        switch ext {
        case "docx":
            guard let xmlData = entries["word/document.xml"],
                  let xml = String(data: xmlData, encoding: .utf8) else { return nil }
            let text = Self.stripOOXML(xml, paragraphEndTags: ["</w:p>", "</w:tr>", "<w:br/>", "<w:br />"])
            return text.count > limit ? String(text.prefix(limit)) + "\n…（已截断）" : text

        case "pptx":
            let slideKeys = entries.keys
                .filter { $0.hasPrefix("ppt/slides/slide") && $0.hasSuffix(".xml") }
                .sorted { lhs, rhs in
                    Self.trailingNumber(in: lhs) < Self.trailingNumber(in: rhs)
                }
            guard !slideKeys.isEmpty else { return nil }
            var out = ""
            for (idx, key) in slideKeys.enumerated() {
                guard let xmlData = entries[key],
                      let xml = String(data: xmlData, encoding: .utf8) else { continue }
                let slideText = Self.stripOOXML(xml, paragraphEndTags: ["</a:p>", "</a:tr>", "<a:br/>", "<a:br />"])
                guard !slideText.isEmpty else { continue }
                let block = "--- 第 \(idx + 1) 页 ---\n\(slideText)\n\n"
                if out.count + block.count > limit {
                    let remain = max(0, limit - out.count)
                    if remain > 0 { out += String(block.prefix(remain)) + "\n…（已截断）" }
                    break
                }
                out += block
            }
            return out.trimmingCharacters(in: .whitespacesAndNewlines)

        case "xlsx":
            var sharedStrings: [String] = []
            if let ssData = entries["xl/sharedStrings.xml"],
               let ssXML = String(data: ssData, encoding: .utf8) {
                sharedStrings = Self.extractXMLBlocks(in: ssXML, tag: "si").map {
                    Self.stripOOXML($0, paragraphEndTags: []).replacingOccurrences(of: "\n", with: " ")
                }
            }
            let sheetKeys = entries.keys
                .filter { $0.hasPrefix("xl/worksheets/sheet") && $0.hasSuffix(".xml") }
                .sorted { lhs, rhs in
                    Self.trailingNumber(in: lhs) < Self.trailingNumber(in: rhs)
                }
            guard !sheetKeys.isEmpty else { return nil }
            var out = ""
            for (idx, key) in sheetKeys.enumerated() {
                guard let xmlData = entries[key],
                      let xml = String(data: xmlData, encoding: .utf8) else { continue }
                let rows = Self.extractXMLBlocks(in: xml, tag: "row")
                var lines: [String] = []
                for row in rows {
                    let cells = Self.extractXMLBlocks(in: row, tag: "c")
                    var values: [String] = []
                    for cell in cells {
                        let isShared = cell.contains("t=\"s\"")
                        let rawValue = Self.extractXMLBlocks(in: cell, tag: "v").first
                            ?? Self.extractXMLBlocks(in: cell, tag: "t").first
                            ?? ""
                        let cleaned: String
                        if isShared, let idxVal = Int(rawValue.trimmingCharacters(in: .whitespacesAndNewlines)),
                           idxVal >= 0, idxVal < sharedStrings.count {
                            cleaned = sharedStrings[idxVal]
                        } else {
                            cleaned = Self.decodeXMLEntities(rawValue).trimmingCharacters(in: .whitespacesAndNewlines)
                        }
                        if !cleaned.isEmpty { values.append(cleaned) }
                    }
                    if !values.isEmpty { lines.append(values.joined(separator: " | ")) }
                }
                guard !lines.isEmpty else { continue }
                let block = "--- 工作表 \(idx + 1) ---\n\(lines.joined(separator: "\n"))\n\n"
                if out.count + block.count > limit {
                    let remain = max(0, limit - out.count)
                    if remain > 0 { out += String(block.prefix(remain)) + "\n…（已截断）" }
                    break
                }
                out += block
            }
            return out.trimmingCharacters(in: .whitespacesAndNewlines)

        default:
            return nil
        }
    }

    private nonisolated static func trailingNumber(in path: String) -> Int {
        let digits = path.components(separatedBy: CharacterSet.decimalDigits.inverted).joined()
        return Int(digits) ?? 0
    }

    private nonisolated static func extractXMLBlocks(in xml: String, tag: String) -> [String] {
        let pattern = "<\(tag)(?:\\s[^>]*)?>([\\s\\S]*?)</\(tag)>"
        guard let regex = try? NSRegularExpression(pattern: pattern, options: []) else { return [] }
        let full = NSRange(xml.startIndex..<xml.endIndex, in: xml)
        return regex.matches(in: xml, range: full).compactMap { match in
            guard let range = Range(match.range(at: 1), in: xml) else { return nil }
            return String(xml[range])
        }
    }

    private nonisolated static func stripOOXML(_ xml: String, paragraphEndTags: [String]) -> String {
        var text = xml
        for tag in paragraphEndTags {
            text = text.replacingOccurrences(of: tag, with: "\n")
        }
        if let regex = try? NSRegularExpression(pattern: "<[^>]+>", options: []) {
            let full = NSRange(text.startIndex..<text.endIndex, in: text)
            text = regex.stringByReplacingMatches(in: text, range: full, withTemplate: "")
        }
        text = decodeXMLEntities(text)
        let lines = text
            .components(separatedBy: .newlines)
            .map { $0.trimmingCharacters(in: .whitespaces) }
            .filter { !$0.isEmpty }
        return lines.joined(separator: "\n")
    }

    private nonisolated static func decodeXMLEntities(_ value: String) -> String {
        value
            .replacingOccurrences(of: "&amp;", with: "&")
            .replacingOccurrences(of: "&lt;", with: "<")
            .replacingOccurrences(of: "&gt;", with: ">")
            .replacingOccurrences(of: "&quot;", with: "\"")
            .replacingOccurrences(of: "&apos;", with: "'")
            .replacingOccurrences(of: "&#10;", with: "\n")
            .replacingOccurrences(of: "&#13;", with: "")
    }

    private nonisolated static func readZIPEntries(from data: Data) -> [String: Data] {
        let count = data.count
        guard count >= 22 else { return [:] }
        let bytes = [UInt8](data)

        func u16(_ offset: Int) -> Int {
            Int(bytes[offset]) | (Int(bytes[offset + 1]) << 8)
        }
        func u32(_ offset: Int) -> Int {
            Int(bytes[offset])
                | (Int(bytes[offset + 1]) << 8)
                | (Int(bytes[offset + 2]) << 16)
                | (Int(bytes[offset + 3]) << 24)
        }

        let minEOCD = max(0, count - 65_557)
        var eocdOffset: Int?
        var cursor = count - 22
        while cursor >= minEOCD {
            if bytes[cursor] == 0x50 && bytes[cursor + 1] == 0x4b
                && bytes[cursor + 2] == 0x05 && bytes[cursor + 3] == 0x06 {
                eocdOffset = cursor
                break
            }
            cursor -= 1
        }
        guard let eocd = eocdOffset else { return [:] }
        let totalEntries = u16(eocd + 10)
        let cdOffset = u32(eocd + 16)
        guard cdOffset >= 0, cdOffset < count else { return [:] }

        var result: [String: Data] = [:]
        var pos = cdOffset
        for _ in 0..<min(totalEntries, 512) {
            guard pos + 46 <= count,
                  bytes[pos] == 0x50, bytes[pos + 1] == 0x4b,
                  bytes[pos + 2] == 0x01, bytes[pos + 3] == 0x02 else { break }
            let method = u16(pos + 10)
            let compSize = u32(pos + 20)
            let uncompSize = u32(pos + 24)
            let nameLen = u16(pos + 28)
            let extraLen = u16(pos + 30)
            let commentLen = u16(pos + 32)
            let localOffset = u32(pos + 42)
            guard pos + 46 + nameLen <= count else { break }
            let name = String(decoding: bytes[(pos + 46)..<(pos + 46 + nameLen)], as: UTF8.self)
            pos += 46 + nameLen + extraLen + commentLen

            let wanted = name == "word/document.xml"
                || name == "xl/sharedStrings.xml"
                || (name.hasPrefix("ppt/slides/slide") && name.hasSuffix(".xml"))
                || (name.hasPrefix("xl/worksheets/sheet") && name.hasSuffix(".xml"))
            guard wanted, compSize >= 0, uncompSize >= 0, uncompSize <= 16 * 1024 * 1024,
                  localOffset >= 0, localOffset + 30 <= count,
                  bytes[localOffset] == 0x50, bytes[localOffset + 1] == 0x4b,
                  bytes[localOffset + 2] == 0x03, bytes[localOffset + 3] == 0x04 else { continue }

            let lNameLen = u16(localOffset + 26)
            let lExtraLen = u16(localOffset + 28)
            let dataStart = localOffset + 30 + lNameLen + lExtraLen
            guard dataStart >= 0, dataStart + compSize <= count else { continue }
            let slice = Data(bytes[dataStart..<(dataStart + compSize)])
            if method == 0 {
                result[name] = slice
            } else if method == 8, let inflated = Self.inflateRawDeflate(slice, expectedSize: uncompSize) {
                result[name] = inflated
            }
        }
        return result
    }

    private nonisolated static func inflateRawDeflate(_ compressed: Data, expectedSize: Int) -> Data? {
        let maxOut = min(max(expectedSize, 4096), 16 * 1024 * 1024)
        var output = Data(count: maxOut)
        let decodedSize: Int = compressed.withUnsafeBytes { srcRaw in
            guard let srcBase = srcRaw.bindMemory(to: UInt8.self).baseAddress else { return 0 }
            return output.withUnsafeMutableBytes { dstRaw in
                guard let dstBase = dstRaw.bindMemory(to: UInt8.self).baseAddress else { return 0 }
                return compression_decode_buffer(dstBase, maxOut, srcBase, compressed.count, nil, COMPRESSION_ZLIB)
            }
        }
        guard decodedSize > 0 else { return nil }
        output.count = decodedSize
        return output
    }

    private func wireMessages(for sessionID: UUID, continuationPrefix: String? = nil) -> [[String: Any]] {
        var wire: [[String: Any]] = [[
            "role": "system",
            "content": systemPromptText(),
        ]]
        let sessionMessages = sessions.first(where: { $0.id == sessionID })?.messages ?? []
        for message in sessionMessages {
            switch message.role {
            case .user:
                let wireText = message.wireText
                let wireImages = message.allWireImages
                if wireImages.isEmpty {
                    wire.append(["role": "user", "content": wireText])
                } else {
                    var parts: [[String: Any]] = [["type": "text", "text": wireText]]
                    for image in wireImages {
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
        if let prefix = continuationPrefix, !prefix.isEmpty {
            wire.append(["role": "assistant", "content": prefix])
            wire.append(["role": "user", "content": Self.continuationInstruction(for: prefix)])
        }
        return wire
    }

    // MARK: tools

    private static let tools: [[String: Any]] = [
        tool("web_search", "Search the web for up-to-date news, facts, and real-time information. Returns titles, URLs, and snippets.", ["query": "string"]),
        tool("fetch_url", "Fetch an HTTP(S) URL and return its readable text content", ["url": "string"]),
        tool("list_files", "List files under a workspace directory", ["path": "string"]),
        tool("read_file", "Read a file from the workspace (supports UTF-8 text/code as well as PDF with OCR fallback, DOCX, PPTX, and XLSX documents)", ["path": "string"]),
        tool("write_file", "Write a UTF-8 text file in the workspace", ["path": "string", "content": "string"]),
        tool("rename_file", "Rename or move an existing file inside the workspace", ["from": "string", "to": "string"]),
        tool("delete_file", "Delete a file from the workspace", ["path": "string"]),
        [
            "type": "function",
            "function": [
                "name": "create_pptx",
                "description": "Create a real, natively editable 16:9 PowerPoint (.pptx) presentation file in the workspace so the user can preview and download it directly on their phone.",
                "parameters": [
                    "type": "object",
                    "properties": [
                        "path": ["type": "string", "description": "Output filename ending in .pptx, e.g. presentation.pptx"],
                        "title": ["type": "string", "description": "Presentation title"],
                        "theme": ["type": "string", "description": "Color theme: blue (default), dark, green, or warm"],
                        "slides": [
                            "type": "array",
                            "description": "Ordered slides to include in the deck",
                            "items": [
                                "type": "object",
                                "properties": [
                                    "title": ["type": "string", "description": "Slide heading"],
                                    "subtitle": ["type": "string", "description": "Optional subtitle (great for cover/section slides)"],
                                    "bullets": [
                                        "type": "array",
                                        "items": ["type": "string"],
                                        "description": "Optional bullet points",
                                    ],
                                    "body": ["type": "string", "description": "Optional body text paragraph"],
                                    "table": [
                                        "type": "array",
                                        "items": [
                                            "type": "array",
                                            "items": ["type": "string"],
                                        ],
                                        "description": "Optional 2D table rows (first row is header)",
                                    ],
                                ],
                                "required": ["title"],
                            ],
                        ],
                    ],
                    "required": ["path", "slides"],
                ],
            ],
        ],
        [
            "type": "function",
            "function": [
                "name": "create_docx",
                "description": "Create a real, natively editable Microsoft Word (.docx) document file in the workspace so the user can preview and download it directly on their phone.",
                "parameters": [
                    "type": "object",
                    "properties": [
                        "path": ["type": "string", "description": "Output filename ending in .docx, e.g. report.docx"],
                        "title": ["type": "string", "description": "Optional document title at the top"],
                        "content": ["type": "string", "description": "Optional Markdown content (# headings, - bullets, > quotes, | tables, paragraphs). Use this or blocks."],
                        "blocks": [
                            "type": "array",
                            "description": "Optional structured document blocks",
                            "items": [
                                "type": "object",
                                "properties": [
                                    "type": ["type": "string", "description": "heading, paragraph, bullets, quote, or table"],
                                    "level": ["type": "integer", "description": "Heading level 1-3"],
                                    "text": ["type": "string", "description": "Text for heading/paragraph/quote"],
                                    "items": ["type": "array", "items": ["type": "string"], "description": "Items for bullets"],
                                    "rows": [
                                        "type": "array",
                                        "items": ["type": "array", "items": ["type": "string"]],
                                        "description": "2D rows for table (first row is header)",
                                    ],
                                ],
                            ],
                        ],
                    ],
                    "required": ["path"],
                ],
            ],
        ],
        [
            "type": "function",
            "function": [
                "name": "create_xlsx",
                "description": "Create a real, natively editable Microsoft Excel (.xlsx) workbook in the workspace so the user can preview and download it directly on their phone.",
                "parameters": [
                    "type": "object",
                    "properties": [
                        "path": ["type": "string", "description": "Output filename ending in .xlsx, e.g. budget.xlsx"],
                        "sheets": [
                            "type": "array",
                            "description": "Worksheets in the workbook",
                            "items": [
                                "type": "object",
                                "properties": [
                                    "name": ["type": "string", "description": "Worksheet tab name"],
                                    "rows": [
                                        "type": "array",
                                        "items": ["type": "array", "items": ["type": "string"]],
                                        "description": "2D rows (first row styled as header; numeric strings become numbers; strings starting with = become Excel formulas)",
                                    ],
                                ],
                                "required": ["name", "rows"],
                            ],
                        ],
                        "rows": [
                            "type": "array",
                            "items": ["type": "array", "items": ["type": "string"]],
                            "description": "Shortcut 2D rows for a single Sheet1 if sheets is omitted",
                        ],
                    ],
                    "required": ["path"],
                ],
            ],
        ],
        [
            "type": "function",
            "function": [
                "name": "create_pdf",
                "description": "Create a clean, paginated PDF (.pdf) file in the workspace from text/Markdown AND/OR images (e.g. combining user-uploaded photos into a single PDF), so the user can preview and download it directly on their phone.",
                "parameters": [
                    "type": "object",
                    "properties": [
                        "path": ["type": "string", "description": "Output filename ending in .pdf, e.g. summary.pdf"],
                        "title": ["type": "string", "description": "Optional document title"],
                        "content": ["type": "string", "description": "Optional plain text or Markdown content (# headings, - bullets, paragraphs)"],
                        "images": [
                            "type": "array",
                            "items": ["type": "string"],
                            "description": "Optional ordered list of workspace image paths (e.g. uploads/xxx.jpg) to place into the PDF, one image per page",
                        ],
                        "use_attached_images": [
                            "type": "boolean",
                            "description": "If true, automatically include all images attached in the user's latest message in order",
                        ],
                        "page_size": [
                            "type": "string",
                            "description": "Image page layout: 'a4' (default, auto portrait/landscape A4 with margins) or 'fit' (match each image's aspect ratio edge-to-edge)",
                        ],
                    ],
                    "required": ["path"],
                ],
            ],
        ],
        [
            "type": "function",
            "function": [
                "name": "merge_pdf",
                "description": "Merge multiple workspace PDF files and/or image files into a single PDF in the specified order.",
                "parameters": [
                    "type": "object",
                    "properties": [
                        "path": ["type": "string", "description": "Output filename ending in .pdf, e.g. merged.pdf"],
                        "inputs": [
                            "type": "array",
                            "items": ["type": "string"],
                            "description": "Ordered workspace paths of .pdf and/or image files (.jpg, .png, .heic, .webp) to merge",
                        ],
                    ],
                    "required": ["path", "inputs"],
                ],
            ],
        ],
        [
            "type": "function",
            "function": [
                "name": "split_pdf",
                "description": "Extract specific pages or page ranges (1-based, e.g. '1-3,5,7-9') from a workspace PDF into a new PDF file.",
                "parameters": [
                    "type": "object",
                    "properties": [
                        "input": ["type": "string", "description": "Source PDF path in the workspace"],
                        "pages": ["type": "string", "description": "1-based page specification, e.g. '1-3', '2,4,6-8'"],
                        "path": ["type": "string", "description": "Output filename ending in .pdf"],
                    ],
                    "required": ["input", "pages", "path"],
                ],
            ],
        ],
        [
            "type": "function",
            "function": [
                "name": "pdf_to_images",
                "description": "Render pages of a workspace PDF into high-resolution JPG or PNG image files so the user can preview or save individual pages.",
                "parameters": [
                    "type": "object",
                    "properties": [
                        "input": ["type": "string", "description": "Source PDF path in the workspace"],
                        "pages": ["type": "string", "description": "Optional 1-based page range, e.g. '1-5' (defaults to all pages, up to 20)"],
                        "output_prefix": ["type": "string", "description": "Optional filename prefix for output images"],
                        "format": ["type": "string", "description": "'jpg' (default) or 'png'"],
                    ],
                    "required": ["input"],
                ],
            ],
        ],
        [
            "type": "function",
            "function": [
                "name": "create_zip",
                "description": "Package one or more workspace files into a single downloadable .zip archive.",
                "parameters": [
                    "type": "object",
                    "properties": [
                        "path": ["type": "string", "description": "Output filename ending in .zip, e.g. archive.zip"],
                        "files": [
                            "type": "array",
                            "items": ["type": "string"],
                            "description": "Workspace relative paths of files to include in the archive",
                        ],
                    ],
                    "required": ["path", "files"],
                ],
            ],
        ],
        [
            "type": "function",
            "function": [
                "name": "render_image",
                "description": "Render rich self-contained SVG or HTML/CSS markup natively into a crisp PNG image in the workspace and display it inline in the chat. Works with any text model for illustrations, diagrams, charts, posters, icons, and cards.",
                "parameters": [
                    "type": "object",
                    "properties": [
                        "path": ["type": "string", "description": "Output filename ending in .png, e.g. 'cat.png' or 'poster.png'"],
                        "svg": ["type": "string", "description": "Complete <svg ...>...</svg> markup with explicit viewBox"],
                        "html": ["type": "string", "description": "Self-contained HTML/CSS snippet (alternative to svg)"],
                        "width": ["type": "integer", "description": "Output PNG width in pixels (256-2048, default 1024)"],
                        "height": ["type": "integer", "description": "Output PNG height in pixels (256-2048, default 1024)"],
                        "background": ["type": "string", "description": "CSS background color, e.g. '#FFFFFF' or 'transparent'"],
                    ],
                    "required": ["path"],
                ],
            ],
        ],
        [
            "type": "function",
            "function": [
                "name": "generate_image",
                "description": "Generate an image via the active provider's OpenAI-compatible /images/generations endpoint, save it to the workspace, and display it inline. If the provider does not support /images/generations, fall back to render_image.",
                "parameters": [
                    "type": "object",
                    "properties": [
                        "prompt": ["type": "string", "description": "Detailed description of the image to generate"],
                        "path": ["type": "string", "description": "Optional output filename ending in .png or .jpg"],
                        "size": ["type": "string", "description": "Image size, e.g. '1024x1024', '1024x1536', or '1536x1024'"],
                        "model": ["type": "string", "description": "Optional explicit image generation model ID"],
                    ],
                    "required": ["prompt"],
                ],
            ],
        ],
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

    private func appendToolMessage(_ message: LocalMessage, to sessionID: UUID) {
        guard let sIdx = sessions.firstIndex(where: { $0.id == sessionID }) else { return }
        sessions[sIdx].messages.append(message)
        sessions[sIdx].updated = Date()
    }

    @discardableResult
    private func perform(_ call: ToolCall, sessionID: UUID) async throws -> (writtenPaths: [String], generatedImages: [String]) {
        let arguments = (try? JSONSerialization.jsonObject(with: Data(call.arguments.utf8))) as? [String: Any] ?? [:]
        let summary: String
        if call.name == "web_search", let query = arguments["query"] as? String, !query.isEmpty {
            summary = "调用 web_search：\(query)"
        } else if call.name == "fetch_url", let url = arguments["url"] as? String, !url.isEmpty {
            summary = "调用 fetch_url：\(url)"
        } else if call.name == "write_file", let path = arguments["path"] as? String, !path.isEmpty {
            summary = "写入文件：\(path)"
        } else if ["create_pptx", "create_docx", "create_xlsx", "create_pdf", "merge_pdf", "split_pdf", "create_zip"].contains(call.name),
                  let path = arguments["path"] as? String, !path.isEmpty {
            summary = "生成文档：\(path)"
        } else if call.name == "render_image" || call.name == "generate_image" {
            let path = (arguments["path"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
            summary = path.isEmpty ? "生成图片" : "生成图片：\(path)"
        } else if call.name == "pdf_to_images", let input = arguments["input"] as? String, !input.isEmpty {
            summary = "导出 PDF 页面图片：\(input)"
        } else if call.name == "rename_file", let to = arguments["to"] as? String, !to.isEmpty {
            summary = "重命名文件：\(to)"
        } else if call.name == "delete_file", let path = arguments["path"] as? String, !path.isEmpty {
            summary = "删除文件：\(path)"
        } else if call.name == "ask_question" {
            summary = "等待你回答提问"
        } else {
            summary = "调用 \(call.name)"
        }
        appendToolMessage(LocalMessage(role: .tool, text: summary, toolName: call.name, createdAt: Date()), to: sessionID)
        persist()
        let result: String
        var writtenPaths: [String] = []
        var generatedImages: [String] = []
        do {
            if !(await allowed(call, sessionID: sessionID)) {
                result = "用户拒绝了这次操作。"
                appendToolMessage(LocalMessage(role: .tool, text: result, toolName: call.name, createdAt: Date()), to: sessionID)
                persist()
                return ([], [])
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
                    writtenPaths = [outcome.relativePath]
                case "rename_file":
                    let outcome = try renameFile(from: arguments["from"] as? String ?? "",
                                                 to: arguments["to"] as? String ?? "")
                    result = outcome.summary
                    writtenPaths = [outcome.relativePath]
                case "delete_file":
                    result = try deleteFile(arguments["path"] as? String ?? "")
                case "create_pptx":
                    let outcome = try createPPTX(arguments)
                    result = outcome.summary
                    writtenPaths = [outcome.relativePath]
                case "create_docx":
                    let outcome = try createDOCX(arguments)
                    result = outcome.summary
                    writtenPaths = [outcome.relativePath]
                case "create_xlsx":
                    let outcome = try createXLSX(arguments)
                    result = outcome.summary
                    writtenPaths = [outcome.relativePath]
                case "create_pdf":
                    let outcome = try createPDF(arguments, sessionID: sessionID)
                    result = outcome.summary
                    writtenPaths = [outcome.relativePath]
                case "merge_pdf":
                    let outcome = try mergePDF(arguments)
                    result = outcome.summary
                    writtenPaths = [outcome.relativePath]
                case "split_pdf":
                    let outcome = try splitPDF(arguments)
                    result = outcome.summary
                    writtenPaths = [outcome.relativePath]
                case "pdf_to_images":
                    let outcome = try pdfToImages(arguments)
                    result = outcome.summary
                    writtenPaths = outcome.relativePaths
                case "create_zip":
                    let outcome = try createZip(arguments)
                    result = outcome.summary
                    writtenPaths = [outcome.relativePath]
                case "render_image":
                    let outcome = try await renderImage(arguments)
                    result = outcome.summary
                    writtenPaths = [outcome.relativePath]
                    if let preview = outcome.previewBase64 { generatedImages = [preview] }
                case "generate_image":
                    let outcome = try await generateImage(arguments)
                    result = outcome.summary
                    if let rel = outcome.relativePath { writtenPaths = [rel] }
                    if let preview = outcome.previewBase64 { generatedImages = [preview] }
                case "fetch_url": result = try await fetch(arguments["url"] as? String ?? "")
                case "ask_question": result = await askUserQuestion(arguments, sessionID: sessionID)
                default: result = "未知工具：\(call.name)"
                }
            }
        } catch {
            result = "失败：\(message(error))"
        }
        if !writtenPaths.isEmpty {
            workspaceFileRevision &+= 1
        }
        appendToolMessage(LocalMessage(role: .tool, text: result, toolName: call.name, createdAt: Date()), to: sessionID)
        persist()
        return (writtenPaths, generatedImages)
    }

    private func askUserQuestion(_ arguments: [String: Any], sessionID: UUID) async -> String {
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

        sessionQuestionContinuations.removeValue(forKey: sessionID)?.resume(returning: "提问已被新的提问替换。")
        sessionPendingQuestions[sessionID] = QuestionPromptRequest(id: UUID().uuidString, questions: items)
        return await withCheckedContinuation { continuation in
            sessionQuestionContinuations[sessionID] = continuation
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

    private func resolveExistingFile(_ rawPath: String) throws -> URL {
        let exact = try resolve(rawPath)
        if FileManager.default.fileExists(atPath: exact.path) {
            return exact
        }
        let needle = (rawPath as NSString).lastPathComponent.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !needle.isEmpty else { return exact }
        let uploadsDir = workspace.appendingPathComponent("uploads", isDirectory: true)
        if let entries = try? FileManager.default.contentsOfDirectory(atPath: uploadsDir.path) {
            let matches = entries
                .filter { $0 == needle || $0.hasSuffix("-\(needle)") }
                .compactMap { name -> (URL, Date)? in
                    let candidate = uploadsDir.appendingPathComponent(name)
                    let mtime = (try? FileManager.default.attributesOfItem(atPath: candidate.path)[.modificationDate] as? Date) ?? .distantPast
                    return (candidate, mtime)
                }
                .sorted { $0.1 > $1.1 }
            if let best = matches.first?.0 {
                return best
            }
        }
        return exact
    }

    private func read(_ path: String) throws -> String {
        let url = try resolveExistingFile(path)
        let ext = url.pathExtension.lowercased()
        let mimeType = Self.inferLocalMimeType(for: ext)
        if ["pdf", "docx", "pptx", "xlsx"].contains(ext) {
            if let extracted = Self.extractReadableText(from: url, ext: ext, mimeType: mimeType, limit: 48_000),
               !extracted.isEmpty {
                return extracted
            }
            return "（无法从该 \(ext.uppercased()) 文件提取可读文本）"
        }
        let data = try Data(contentsOf: url)
        let text = String(decoding: data.prefix(200_000), as: UTF8.self)
        return text.isEmpty ? "（空文件）" : text
    }

    private func renameFile(from: String, to: String) throws -> (summary: String, relativePath: String) {
        let fromRel = normalizedRelativePath(from)
        let toRel = normalizedRelativePath(to)
        guard !fromRel.isEmpty, !toRel.isEmpty else { throw LocalAgentError.outsideWorkspace }
        let srcURL = try resolveExistingFile(fromRel)
        let dstURL = try resolve(toRel)
        guard FileManager.default.fileExists(atPath: srcURL.path) else {
            throw LocalAgentError.toolFailed("找不到源文件：\(fromRel)")
        }
        if srcURL.standardizedFileURL == dstURL.standardizedFileURL {
            return (summary: "文件名未变化：\(toRel)", relativePath: toRel)
        }
        try FileManager.default.createDirectory(at: dstURL.deletingLastPathComponent(), withIntermediateDirectories: true)
        if FileManager.default.fileExists(atPath: dstURL.path) {
            try FileManager.default.removeItem(at: dstURL)
        }
        try FileManager.default.moveItem(at: srcURL, to: dstURL)
        let base = workspace.standardizedFileURL.path
        let resolvedRel = dstURL.path.hasPrefix(base + "/")
            ? String(dstURL.path.dropFirst(base.count + 1))
            : dstURL.lastPathComponent
        return (summary: "已重命名为 \(resolvedRel)", relativePath: resolvedRel)
    }

    private func deleteFile(_ path: String) throws -> String {
        let rel = normalizedRelativePath(path)
        guard !rel.isEmpty else { throw LocalAgentError.outsideWorkspace }
        let url = try resolve(rel)
        guard url.standardizedFileURL != workspace.standardizedFileURL else {
            throw LocalAgentError.outsideWorkspace
        }
        guard FileManager.default.fileExists(atPath: url.path) else {
            throw LocalAgentError.toolFailed("找不到文件：\(rel)")
        }
        try FileManager.default.removeItem(at: url)
        return "已删除 \(rel)"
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

    private func writeBinary(_ path: String, requiredExtension: String, data: Data) throws -> (summary: String, relativePath: String) {
        var relative = normalizedRelativePath(path)
        guard !relative.isEmpty else { throw LocalAgentError.outsideWorkspace }
        if !relative.lowercased().hasSuffix(".\(requiredExtension.lowercased())") {
            relative += ".\(requiredExtension.lowercased())"
        }
        let url = try resolve(relative)
        try FileManager.default.createDirectory(at: url.deletingLastPathComponent(),
                                                withIntermediateDirectories: true)
        try data.write(to: url, options: Self.writeOptions)
        let base = workspace.standardizedFileURL.path
        let resolvedRelative: String
        if url.path.hasPrefix(base + "/") {
            resolvedRelative = String(url.path.dropFirst(base.count + 1))
        } else {
            resolvedRelative = url.lastPathComponent
        }
        return (
            summary: "已生成 \(resolvedRelative)（\(data.count) 字节）",
            relativePath: resolvedRelative
        )
    }

    private func createPPTX(_ arguments: [String: Any]) throws -> (summary: String, relativePath: String) {
        let path = arguments["path"] as? String ?? "presentation.pptx"
        let title = arguments["title"] as? String
        let theme = arguments["theme"] as? String ?? "blue"
        let rawSlides = (arguments["slides"] as? [[String: Any]]) ?? []
        var slides: [LocalDocumentBuilder.SlideSpec] = rawSlides.map { item in
            let slideTitle = (item["title"] as? String ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
            let subtitle = (item["subtitle"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines)
            let bullets = (item["bullets"] as? [Any])?.map { Self.stringifyCell($0) }.filter { !$0.isEmpty } ?? []
            let body = (item["body"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines)
            let table: [[String]] = ((item["table"] as? [[Any]]) ?? []).map { row in
                row.map { Self.stringifyCell($0) }
            }
            return LocalDocumentBuilder.SlideSpec(
                title: slideTitle.isEmpty ? (title ?? "幻灯片") : slideTitle,
                subtitle: subtitle?.isEmpty == true ? nil : subtitle,
                bullets: bullets,
                body: body?.isEmpty == true ? nil : body,
                table: table
            )
        }
        if slides.isEmpty {
            slides = [LocalDocumentBuilder.SlideSpec(title: title ?? "演示文稿", subtitle: "由 Miao 生成", bullets: [], body: nil, table: [])]
        }
        let data = LocalDocumentBuilder.buildPPTX(title: title ?? slides[0].title, theme: theme, slides: slides)
        return try writeBinary(path, requiredExtension: "pptx", data: data)
    }

    private func createDOCX(_ arguments: [String: Any]) throws -> (summary: String, relativePath: String) {
        let path = arguments["path"] as? String ?? "document.docx"
        let title = (arguments["title"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines)
        var blocks: [LocalDocumentBuilder.DocBlock] = []
        if let rawBlocks = arguments["blocks"] as? [[String: Any]], !rawBlocks.isEmpty {
            for item in rawBlocks {
                let kind = (item["type"] as? String ?? "paragraph").lowercased()
                switch kind {
                case "heading":
                    let level = max(1, min(3, (item["level"] as? Int) ?? 1))
                    let text = (item["text"] as? String ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
                    if !text.isEmpty { blocks.append(.heading(level: level, text: text)) }
                case "bullets", "list":
                    let items = (item["items"] as? [Any])?.map { Self.stringifyCell($0) }.filter { !$0.isEmpty } ?? []
                    if !items.isEmpty { blocks.append(.bullets(items)) }
                case "quote":
                    let text = (item["text"] as? String ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
                    if !text.isEmpty { blocks.append(.quote(text)) }
                case "table":
                    let rows: [[String]] = ((item["rows"] as? [[Any]]) ?? []).map { row in
                        row.map { Self.stringifyCell($0) }
                    }
                    if !rows.isEmpty { blocks.append(.table(rows)) }
                default:
                    let text = (item["text"] as? String ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
                    if !text.isEmpty { blocks.append(.paragraph(text)) }
                }
            }
        }
        if blocks.isEmpty, let content = arguments["content"] as? String, !content.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            blocks = LocalDocumentBuilder.parseMarkdownBlocks(content)
        }
        if blocks.isEmpty {
            blocks = [.paragraph(title ?? "（空文档）")]
        }
        let data = LocalDocumentBuilder.buildDOCX(title: title?.isEmpty == true ? nil : title, blocks: blocks)
        return try writeBinary(path, requiredExtension: "docx", data: data)
    }

    private func createXLSX(_ arguments: [String: Any]) throws -> (summary: String, relativePath: String) {
        let path = arguments["path"] as? String ?? "spreadsheet.xlsx"
        var sheets: [LocalDocumentBuilder.SheetSpec] = []
        if let rawSheets = arguments["sheets"] as? [[String: Any]], !rawSheets.isEmpty {
            for (index, item) in rawSheets.enumerated() {
                let name = (item["name"] as? String ?? "Sheet\(index + 1)").trimmingCharacters(in: .whitespacesAndNewlines)
                let rows: [[String]] = ((item["rows"] as? [[Any]]) ?? []).map { row in
                    row.map { Self.stringifyCell($0) }
                }
                sheets.append(LocalDocumentBuilder.SheetSpec(name: name.isEmpty ? "Sheet\(index + 1)" : name, rows: rows))
            }
        } else if let rawRows = arguments["rows"] as? [[Any]], !rawRows.isEmpty {
            let rows = rawRows.map { row in row.map { Self.stringifyCell($0) } }
            sheets = [LocalDocumentBuilder.SheetSpec(name: "Sheet1", rows: rows)]
        }
        if sheets.isEmpty {
            sheets = [LocalDocumentBuilder.SheetSpec(name: "Sheet1", rows: [["内容"], [""]])]
        }
        let data = LocalDocumentBuilder.buildXLSX(sheets: sheets)
        return try writeBinary(path, requiredExtension: "xlsx", data: data)
    }

    private func recentAttachedImagePaths(for sessionID: UUID) -> [String] {
        guard let msgs = sessions.first(where: { $0.id == sessionID })?.messages else { return [] }
        for msg in msgs.reversed() where msg.role == .user {
            if let ctx = msg.attachmentContext, !ctx.isEmpty {
                var found: [String] = []
                let pattern = #"\[附件图片:[^\]\n]*工作区路径:\s*([^\|\]]+)"#
                if let regex = try? NSRegularExpression(pattern: pattern) {
                    let ns = ctx as NSString
                    for match in regex.matches(in: ctx, range: NSRange(location: 0, length: ns.length)) {
                        let rel = ns.substring(with: match.range(at: 1)).trimmingCharacters(in: .whitespacesAndNewlines)
                        if !rel.isEmpty, !found.contains(rel) { found.append(rel) }
                    }
                }
                if !found.isEmpty { return found }
            }
            if !msg.images.isEmpty { break }
        }
        return []
    }

    private func loadWorkspaceImage(at relativePath: String) throws -> UIImage {
        let url = try resolveExistingFile(relativePath)
        guard FileManager.default.fileExists(atPath: url.path) else {
            throw LocalAgentError.toolFailed("找不到图片文件：\(relativePath)")
        }
        let data = try Data(contentsOf: url)
        guard let image = UIImage(data: data) else {
            throw LocalAgentError.toolFailed("无法解析图片文件：\(relativePath)")
        }
        return image
    }

    private func createPDF(_ arguments: [String: Any], sessionID: UUID) throws -> (summary: String, relativePath: String) {
        let path = arguments["path"] as? String ?? "document.pdf"
        let title = (arguments["title"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines)
        let content = arguments["content"] as? String ?? ""
        let pageSize = (arguments["page_size"] as? String ?? "a4").trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let useAttached = (arguments["use_attached_images"] as? Bool) ?? false

        var imagePaths: [String] = []
        if let rawImages = arguments["images"] as? [Any] {
            imagePaths = rawImages
                .compactMap { ($0 as? String)?.trimmingCharacters(in: .whitespacesAndNewlines) }
                .filter { !$0.isEmpty }
        }
        if imagePaths.isEmpty && (useAttached || content.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty) {
            imagePaths = recentAttachedImagePaths(for: sessionID)
        }

        var loadedImages: [UIImage] = []
        if !imagePaths.isEmpty {
            for rel in imagePaths {
                loadedImages.append(try loadWorkspaceImage(at: rel))
            }
        } else if useAttached || content.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            // Fallback for older sessions whose user images were only stored as base64 in message.images
            if let lastWithImages = sessions.first(where: { $0.id == sessionID })?.messages.last(where: { $0.role == .user && !$0.images.isEmpty }) {
                for b64 in lastWithImages.images {
                    if let raw = Data(base64Encoded: b64), let img = UIImage(data: raw) {
                        loadedImages.append(img)
                    }
                }
            }
        }

        if content.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty && loadedImages.isEmpty {
            throw LocalAgentError.toolFailed("请提供文本内容或图片路径以生成 PDF。")
        }

        let data = LocalDocumentBuilder.buildPDF(
            title: title?.isEmpty == true ? nil : title,
            content: content,
            images: loadedImages,
            pageSize: pageSize
        )
        let outcome = try writeBinary(path, requiredExtension: "pdf", data: data)
        if !loadedImages.isEmpty {
            return (
                summary: "已生成 \(outcome.relativePath)（含 \(loadedImages.count) 张图片，\(data.count) 字节）",
                relativePath: outcome.relativePath
            )
        }
        return outcome
    }

    private func mergePDF(_ arguments: [String: Any]) throws -> (summary: String, relativePath: String) {
        let path = arguments["path"] as? String ?? "merged.pdf"
        let inputs = ((arguments["inputs"] as? [Any]) ?? [])
            .compactMap { ($0 as? String)?.trimmingCharacters(in: .whitespacesAndNewlines) }
            .filter { !$0.isEmpty }
        guard !inputs.isEmpty else {
            throw LocalAgentError.toolFailed("merge_pdf 至少需要一个输入文件。")
        }
        let merged = PDFDocument()
        var totalPages = 0
        for rel in inputs {
            let url = try resolveExistingFile(rel)
            guard FileManager.default.fileExists(atPath: url.path) else {
                throw LocalAgentError.toolFailed("找不到输入文件：\(rel)")
            }
            let ext = url.pathExtension.lowercased()
            if ext == "pdf" {
                guard let doc = PDFDocument(url: url) else {
                    throw LocalAgentError.toolFailed("无法打开 PDF：\(rel)")
                }
                for idx in 0..<doc.pageCount {
                    if let page = doc.page(at: idx) {
                        let copy = (page.copy() as? PDFPage) ?? page
                        merged.insert(copy, at: merged.pageCount)
                        totalPages += 1
                    }
                }
            } else {
                let img = try loadWorkspaceImage(at: rel)
                let singlePDFData = LocalDocumentBuilder.buildPDF(title: nil, content: "", images: [img], pageSize: "a4")
                if let imgDoc = PDFDocument(data: singlePDFData), let page = imgDoc.page(at: 0) {
                    let copy = (page.copy() as? PDFPage) ?? page
                    merged.insert(copy, at: merged.pageCount)
                    totalPages += 1
                }
            }
        }
        guard totalPages > 0, let data = merged.dataRepresentation() else {
            throw LocalAgentError.toolFailed("合并 PDF 失败：没有可写入的页面。")
        }
        let outcome = try writeBinary(path, requiredExtension: "pdf", data: data)
        return (
            summary: "已合并生成 \(outcome.relativePath)（共 \(totalPages) 页，\(data.count) 字节）",
            relativePath: outcome.relativePath
        )
    }

    nonisolated static func parsePageRange(_ spec: String, pageCount: Int) -> [Int] {
        guard pageCount > 0 else { return [] }
        let cleaned = spec
            .replacingOccurrences(of: "，", with: ",")
            .replacingOccurrences(of: "、", with: ",")
            .replacingOccurrences(of: "—", with: "-")
            .replacingOccurrences(of: "–", with: "-")
            .replacingOccurrences(of: "到", with: "-")
            .trimmingCharacters(in: .whitespacesAndNewlines)
        if cleaned.isEmpty || cleaned.lowercased() == "all" {
            return Array(0..<pageCount)
        }
        var indices: [Int] = []
        for token in cleaned.split(separator: ",") {
            let part = token.trimmingCharacters(in: .whitespaces)
            if part.contains("-") {
                let bounds = part.split(separator: "-", maxSplits: 1).map { $0.trimmingCharacters(in: .whitespaces) }
                let startOne = Int(bounds.first ?? "") ?? 1
                let endOne = bounds.count > 1 ? (Int(bounds[1]) ?? pageCount) : pageCount
                let lo = max(1, min(startOne, endOne))
                let hi = min(pageCount, max(startOne, endOne))
                if lo <= hi {
                    for p in lo...hi { indices.append(p - 1) }
                }
            } else if let oneBased = Int(part), oneBased >= 1, oneBased <= pageCount {
                indices.append(oneBased - 1)
            }
        }
        return indices
    }

    private func splitPDF(_ arguments: [String: Any]) throws -> (summary: String, relativePath: String) {
        let input = (arguments["input"] as? String ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
        let pagesSpec = (arguments["pages"] as? String ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
        let path = arguments["path"] as? String ?? "split.pdf"
        guard !input.isEmpty else { throw LocalAgentError.toolFailed("请提供源 PDF 路径。") }
        let srcURL = try resolveExistingFile(input)
        guard let doc = PDFDocument(url: srcURL) else {
            throw LocalAgentError.toolFailed("无法打开源 PDF：\(input)")
        }
        let indices = Self.parsePageRange(pagesSpec, pageCount: doc.pageCount)
        guard !indices.isEmpty else {
            throw LocalAgentError.toolFailed("页码范围「\(pagesSpec)」无效（该 PDF 共 \(doc.pageCount) 页）。")
        }
        let outDoc = PDFDocument()
        for idx in indices {
            if let page = doc.page(at: idx) {
                let copy = (page.copy() as? PDFPage) ?? page
                outDoc.insert(copy, at: outDoc.pageCount)
            }
        }
        guard outDoc.pageCount > 0, let data = outDoc.dataRepresentation() else {
            throw LocalAgentError.toolFailed("导出拆分后的 PDF 失败。")
        }
        let outcome = try writeBinary(path, requiredExtension: "pdf", data: data)
        return (
            summary: "已提取 \(outDoc.pageCount) 页到 \(outcome.relativePath)（\(data.count) 字节）",
            relativePath: outcome.relativePath
        )
    }

    private func pdfToImages(_ arguments: [String: Any]) throws -> (summary: String, relativePaths: [String]) {
        let input = (arguments["input"] as? String ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
        guard !input.isEmpty else { throw LocalAgentError.toolFailed("请提供源 PDF 路径。") }
        let srcURL = try resolveExistingFile(input)
        guard let doc = PDFDocument(url: srcURL) else {
            throw LocalAgentError.toolFailed("无法打开源 PDF：\(input)")
        }
        let pagesSpec = (arguments["pages"] as? String ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
        var indices = Self.parsePageRange(pagesSpec, pageCount: doc.pageCount)
        if indices.isEmpty {
            throw LocalAgentError.toolFailed("页码范围「\(pagesSpec)」无效（该 PDF 共 \(doc.pageCount) 页）。")
        }
        if indices.count > 20 {
            indices = Array(indices.prefix(20))
        }
        let format = (arguments["format"] as? String ?? "jpg").trimmingCharacters(in: .whitespacesAndNewlines).lowercased() == "png" ? "png" : "jpg"
        let rawPrefix = (arguments["output_prefix"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines)
        let defaultPrefix = srcURL.deletingPathExtension().lastPathComponent
        let prefix = (rawPrefix?.isEmpty == false ? rawPrefix! : defaultPrefix)

        var paths: [String] = []
        for idx in indices {
            guard let page = doc.page(at: idx),
                  let image = Self.renderPDFPageImage(page, maxEdge: 2048) else { continue }
            let data: Data?
            if format == "png" {
                data = image.pngData()
            } else {
                data = image.jpegData(compressionQuality: 0.9)
            }
            guard let imgData = data else { continue }
            let outName = String(format: "%@_p%02d.%@", prefix, idx + 1, format)
            let outcome = try writeBinary(outName, requiredExtension: format, data: imgData)
            paths.append(outcome.relativePath)
        }
        guard !paths.isEmpty else {
            throw LocalAgentError.toolFailed("未能渲染出 PDF 页面图片。")
        }
        return (
            summary: "已导出 \(paths.count) 页图片：\(paths.joined(separator: "、"))",
            relativePaths: paths
        )
    }

    private func createZip(_ arguments: [String: Any]) throws -> (summary: String, relativePath: String) {
        let path = arguments["path"] as? String ?? "archive.zip"
        let files = ((arguments["files"] as? [Any]) ?? [])
            .compactMap { ($0 as? String)?.trimmingCharacters(in: .whitespacesAndNewlines) }
            .filter { !$0.isEmpty }
        guard !files.isEmpty else {
            throw LocalAgentError.toolFailed("create_zip 至少需要一个文件。")
        }
        var entries: [(path: String, data: Data)] = []
        var usedNames = Set<String>()
        for rel in files {
            let url = try resolveExistingFile(rel)
            guard FileManager.default.fileExists(atPath: url.path) else {
                throw LocalAgentError.toolFailed("找不到要打包的文件：\(rel)")
            }
            let data = try Data(contentsOf: url)
            var entryName = url.lastPathComponent
            if !usedNames.insert(entryName).inserted {
                let stem = url.deletingPathExtension().lastPathComponent
                let ext = url.pathExtension
                var suffix = 2
                while true {
                    let cand = ext.isEmpty ? "\(stem)_\(suffix)" : "\(stem)_\(suffix).\(ext)"
                    if usedNames.insert(cand).inserted {
                        entryName = cand
                        break
                    }
                    suffix += 1
                }
            }
            entries.append((path: entryName, data: data))
        }
        let zipData = LocalDocumentBuilder.buildArchive(entries)
        let outcome = try writeBinary(path, requiredExtension: "zip", data: zipData)
        return (
            summary: "已打包 \(entries.count) 个文件到 \(outcome.relativePath)（\(zipData.count) 字节）",
            relativePath: outcome.relativePath
        )
    }

    private static func stringifyCell(_ value: Any) -> String {
        if let s = value as? String { return s }
        if let n = value as? NSNumber {
            if CFGetTypeID(n) == CFBooleanGetTypeID() {
                return n.boolValue ? "TRUE" : "FALSE"
            }
            return n.stringValue
        }
        return String(describing: value)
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

    /// Resolves files attached by the user in this turn for native preview/playback cards.
    func attachedFiles(for message: LocalMessage) -> [RemoteDownloadedFile] {
        guard message.role == .user, !message.files.isEmpty else { return [] }
        var seen = Set<String>()
        return message.files.compactMap { rel in
            guard let file = localDownloadedFile(for: rel), seen.insert(file.localURL.path).inserted else {
                return nil
            }
            return file
        }
    }

    /// Allocates a unique non-clobbering path inside the workspace so regenerating an image
    /// with the same filename never overwrites a previous turn's or session's artifact.
    private func uniqueNonClobberingPath(_ rawPath: String, defaultName: String, requiredExtension: String) throws -> (url: URL, relativePath: String) {
        let trimmed = rawPath.trimmingCharacters(in: .whitespacesAndNewlines)
        let extLower = requiredExtension.lowercased()
        let initial = trimmed.isEmpty ? defaultName : (trimmed.lowercased().hasSuffix(".\(extLower)") ? trimmed : "\(trimmed).\(extLower)")
        let initialURL = try resolve(initial)
        if !FileManager.default.fileExists(atPath: initialURL.path) {
            return (initialURL, normalizedRelativePath(initial))
        }
        let ns = initial as NSString
        let dir = ns.deletingLastPathComponent
        let stem = (ns.lastPathComponent as NSString).deletingPathExtension
        for suffix in 2...999 {
            let candidateName = "\(stem)_\(suffix).\(extLower)"
            let candidateRel = dir.isEmpty || dir == "." ? candidateName : "\(dir)/\(candidateName)"
            let candidateURL = try resolve(candidateRel)
            if !FileManager.default.fileExists(atPath: candidateURL.path) {
                return (candidateURL, normalizedRelativePath(candidateRel))
            }
        }
        let fallbackName = "\(stem)_\(UUID().uuidString.prefix(6)).\(extLower)"
        let fallbackRel = dir.isEmpty || dir == "." ? fallbackName : "\(dir)/\(fallbackName)"
        let fallbackURL = try resolve(fallbackRel)
        return (fallbackURL, normalizedRelativePath(fallbackRel))
    }

    private func renderImage(_ arguments: [String: Any]) async throws -> (summary: String, relativePath: String, previewBase64: String?) {
        let rawPath = (arguments["path"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        let svg = arguments["svg"] as? String
        let html = arguments["html"] as? String
        let width = max(256, min(2048, (arguments["width"] as? Int) ?? Int((arguments["width"] as? Double) ?? 1024)))
        let height = max(256, min(2048, (arguments["height"] as? Int) ?? Int((arguments["height"] as? Double) ?? 1024)))
        let background = ((arguments["background"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines)).flatMap { $0.isEmpty ? nil : $0 } ?? "#FFFFFF"

        let bodyMarkup: String
        if let svg, !svg.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            bodyMarkup = svg.trimmingCharacters(in: .whitespacesAndNewlines)
        } else if let html, !html.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            bodyMarkup = html.trimmingCharacters(in: .whitespacesAndNewlines)
        } else {
            throw LocalAgentError.toolFailed("请提供 svg 或 html 内容用于渲染图片")
        }

        let lower = bodyMarkup.lowercased()
        let document: String
        if lower.hasPrefix("<!doctype") || lower.hasPrefix("<html") {
            document = bodyMarkup
        } else {
            document = """
            <!DOCTYPE html><html><head><meta charset="utf-8"><style>
            *{box-sizing:border-box;}
            html,body{margin:0;padding:0;width:\(width)px;height:\(height)px;overflow:hidden;background:\(background);display:flex;align-items:center;justify-content:center;font-family:-apple-system,BlinkMacSystemFont,'PingFang SC',sans-serif;}
            svg{max-width:100%;max-height:100%;width:100%;height:100%;display:block;}
            </style></head><body>\(bodyMarkup)</body></html>
            """
        }

        let image = try await OffscreenWebImageRenderer.render(html: document, width: width, height: height, opaque: background.lowercased() != "transparent")
        guard let pngData = image.pngData() else {
            throw LocalAgentError.toolFailed("PNG 编码失败")
        }
        let (url, rel) = try uniqueNonClobberingPath(rawPath, defaultName: "image.png", requiredExtension: "png")
        try FileManager.default.createDirectory(at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
        try pngData.write(to: url, options: Self.writeOptions)
        let preview = Self.jpeg(image, maxEdge: 1024, quality: 0.85)
        return ("已生成 \(rel)（\(pngData.count) 字节，\(width)×\(height) PNG）", rel, preview)
    }

    private func generateImage(_ arguments: [String: Any]) async throws -> (summary: String, relativePath: String?, previewBase64: String?) {
        let prompt = (arguments["prompt"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        guard !prompt.isEmpty else {
            throw LocalAgentError.toolFailed("请提供要生成的图片描述（prompt）")
        }
        let rawPath = (arguments["path"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        let size = ((arguments["size"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines)).flatMap { $0.isEmpty ? nil : $0 } ?? "1024x1024"
        let explicitModel = (arguments["model"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""

        let active = provider
        let apiKey = active.apiKey.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !apiKey.isEmpty else {
            return ("当前未配置模型 API Key，无法调用生图接口。如果是插画、图标、流程图或海报，请改用 render_image 工具生成 PNG 图片。", nil, nil)
        }
        var base = active.baseURL.trimmingCharacters(in: .whitespacesAndNewlines)
        while base.hasSuffix("/") { base.removeLast() }
        for suffix in ["/chat/completions", "/responses", "/messages"] {
            if base.hasSuffix(suffix) {
                base.removeLast(suffix.count)
            }
        }
        guard let endpoint = URL(string: "\(base)/images/generations") else {
            return ("当前模型服务商未配置有效的接口地址，请改用 render_image 工具绘制 SVG/HTML 并渲染为 PNG 图片。", nil, nil)
        }

        var payload: [String: Any] = [
            "prompt": prompt,
            "size": size,
            "n": 1,
            "response_format": "b64_json",
        ]
        let chosenModel: String
        if !explicitModel.isEmpty {
            chosenModel = explicitModel
        } else {
            let lower = active.model.lowercased()
            let keywords = ["image", "dall-e", "seedream", "flux", "imagen", "cogview", "wanx", "kolors"]
            chosenModel = keywords.contains(where: { lower.contains($0) }) ? active.model : ""
        }
        if !chosenModel.isEmpty {
            payload["model"] = chosenModel
        }

        var req = URLRequest(url: endpoint)
        req.httpMethod = "POST"
        req.timeoutInterval = 90
        req.setValue("Bearer \(apiKey)", forHTTPHeaderField: "Authorization")
        req.setValue("application/json", forHTTPHeaderField: "Content-Type")
        req.setValue("application/json", forHTTPHeaderField: "Accept")
        req.httpBody = try JSONSerialization.data(withJSONObject: payload)

        let (data, response) = try await URLSession.shared.data(for: req)
        let status = (response as? HTTPURLResponse)?.statusCode ?? 0
        guard (200..<300).contains(status) else {
            let snippet = String(data: data.prefix(240), encoding: .utf8)?.replacingOccurrences(of: "\n", with: " ") ?? ""
            let suffix = snippet.isEmpty ? "" : ": \(snippet)"
            return (
                "当前模型服务商暂不支持 /images/generations 文生图接口（HTTP \(status)\(suffix)）。"
                    + "如果是插画、图标、流程图、海报、信息图或卡片，请立刻改用 render_image 工具用精美 SVG/HTML 渲染高清 PNG 展示给用户；"
                    + "如果是写实照片，请如实告知用户当前模型暂不支持 AI 写实生图，并提示可在设置中配置支持生图的模型。",
                nil,
                nil
            )
        }

        guard let obj = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
              let list = obj["data"] as? [[String: Any]],
              let first = list.first else {
            throw LocalAgentError.toolFailed("生图接口返回格式异常")
        }

        let imageData: Data
        if let b64 = first["b64_json"] as? String, !b64.isEmpty,
           let decoded = Data(base64Encoded: b64, options: .ignoreUnknownCharacters) {
            imageData = decoded
        } else if let urlStr = first["url"] as? String, let imgURL = URL(string: urlStr) {
            let (dlData, dlResp) = try await URLSession.shared.data(from: imgURL)
            let dlCode = (dlResp as? HTTPURLResponse)?.statusCode ?? 0
            guard (200..<300).contains(dlCode), !dlData.isEmpty else {
                throw LocalAgentError.toolFailed("下载生成图片失败（HTTP \(dlCode)）")
            }
            imageData = dlData
        } else {
            throw LocalAgentError.toolFailed("生图接口未返回图片数据")
        }

        let isJpeg = imageData.count >= 2 && imageData[0] == 0xFF && imageData[1] == 0xD8
        let ext = isJpeg ? "jpg" : "png"
        let (fileURL, rel) = try uniqueNonClobberingPath(rawPath, defaultName: "generated_image.\(ext)", requiredExtension: ext)
        try FileManager.default.createDirectory(at: fileURL.deletingLastPathComponent(), withIntermediateDirectories: true)
        try imageData.write(to: fileURL, options: Self.writeOptions)
        let preview = UIImage(data: imageData).flatMap { Self.jpeg($0, maxEdge: 1024, quality: 0.85) }
        return ("已生成 \(rel)（\(imageData.count) 字节）", rel, preview)
    }

    private func isGeneratedFileOverwritten(_ normalizedRel: String, for message: LocalMessage) -> Bool {
        guard !normalizedRel.isEmpty else { return false }
        if let msgIndex = messages.firstIndex(where: { $0.id == message.id }) {
            if msgIndex + 1 < messages.count {
                for later in messages[(msgIndex + 1)...] where later.role == .assistant {
                    if later.files.contains(where: { normalizedRelativePath($0) == normalizedRel }) {
                        return true
                    }
                }
            }
        }
        if let current = currentSession {
            for other in sessions where other.id != current.id && other.updated > current.updated {
                if other.messages.contains(where: { m in
                    m.role == .assistant && m.files.contains(where: { normalizedRelativePath($0) == normalizedRel })
                }) {
                    return true
                }
            }
        }
        return false
    }

    /// Materializes a message's embedded inline preview image into a temp file so tapping
    /// an earlier message whose workspace path was overwritten still opens its exact image.
    func materializeInlineImageFile(messageID: UUID, index: Int, base64: String, preferredName: String? = nil) -> RemoteDownloadedFile? {
        guard let data = Data(base64Encoded: base64), !data.isEmpty else { return nil }
        let isPng = data.count >= 4 && data[0] == 0x89 && data[1] == 0x50 && data[2] == 0x4E && data[3] == 0x47
        let ext = isPng ? "png" : "jpg"
        let mime = isPng ? "image/png" : "image/jpeg"
        let caches = FileManager.default.urls(for: .cachesDirectory, in: .userDomainMask).first ?? FileManager.default.temporaryDirectory
        let dir = caches.appendingPathComponent("miao-inline-images", isDirectory: true)
        try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        let fileName = "inline_\(messageID.uuidString)_\(index).\(ext)"
        let outURL = dir.appendingPathComponent(fileName)
        if !FileManager.default.fileExists(atPath: outURL.path) {
            try? data.write(to: outURL, options: .atomic)
        }
        let displayName: String
        if let preferred = preferredName?.trimmingCharacters(in: .whitespacesAndNewlines), !preferred.isEmpty {
            displayName = (preferred as NSString).lastPathComponent
        } else {
            displayName = "image_\(index + 1).\(ext)"
        }
        return RemoteDownloadedFile(
            remotePath: outURL.path,
            localURL: outURL,
            name: displayName,
            size: Int64(data.count),
            mimeType: mime
        )
    }

    /// Resolves files written during the assistant message's turn, including legacy
    /// sessions saved before `LocalMessage.files` was persisted directly.
    func generatedFiles(for message: LocalMessage) -> [RemoteDownloadedFile] {
        guard message.role == .assistant else { return [] }
        var candidatePaths = message.files
        if candidatePaths.isEmpty, let msgIndex = messages.firstIndex(where: { $0.id == message.id }) {
            candidatePaths = LocalChatSyncEngine.extractLegacyToolFiles(messages: messages, assistantIndex: msgIndex)
        }
        var seen = Set<String>()
        return candidatePaths.compactMap { rel in
            let norm = normalizedRelativePath(rel)
            if isGeneratedFileOverwritten(norm, for: message) {
                return nil
            }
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
        case "pptx": return "application/vnd.openxmlformats-officedocument.presentationml.presentation"
        case "ppt": return "application/vnd.ms-powerpoint"
        case "docx": return "application/vnd.openxmlformats-officedocument.wordprocessingml.document"
        case "doc": return "application/msword"
        case "xlsx": return "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"
        case "xls": return "application/vnd.ms-excel"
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
        default: return "application/octet-stream"
        }
    }

    private static let browserUserAgent = "Mozilla/5.0 (iPhone; CPU iPhone OS 18_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.0 Mobile/15E148 Safari/604.1"

    private static func browserRequest(url: URL) -> URLRequest {
        var request = URLRequest(url: url)
        request.timeoutInterval = 15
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
                let (data, response) = try await Self.webToolSession.data(for: Self.browserRequest(url: url))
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
        let (data, response) = try await Self.webToolSession.data(for: Self.browserRequest(url: url))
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

    private func message(_ error: Error, hasPartialReply: Bool = false) -> String {
        if let value = error as? LocalAgentError { return value.text }
        if let urlError = error as? URLError {
            switch urlError.code {
            case .timedOut:
                return hasPartialReply
                    ? "模型响应超时（已自动重连），已保留已生成内容，可点击「继续生成」从断点续写"
                    : "模型响应超时（已自动重试），请检查网络或切换更快的模型后再试"
            case .networkConnectionLost, .notConnectedToInternet, .cannotConnectToHost:
                return hasPartialReply
                    ? "网络连接中断（已自动重连），已保留已生成内容，可点击「继续生成」从断点续写"
                    : "网络连接中断（已自动重试），请检查网络后再试"
            default:
                break
            }
        }
        return error.localizedDescription
    }
}

enum LocalAgentError: Error, Sendable {
    case badEndpoint, badResponse, outsideWorkspace
    case provider(Int, String)
    case toolFailed(String)

    var text: String {
        switch self {
        case .badEndpoint: return "接口地址无效"
        case .badResponse: return "模型返回了无法解析的内容"
        case .outsideWorkspace: return "路径超出了本机工作区"
        case .provider(let status, let body): return "服务商返回 \(status)：\(body)"
        case .toolFailed(let reason): return reason
        }
    }
}

/// Zero-dependency native OOXML (`.pptx`, `.docx`, `.xlsx`) and `.pdf` builder for on-device Miao.
enum LocalDocumentBuilder {
    struct SlideSpec: Sendable {
        let title: String
        let subtitle: String?
        let bullets: [String]
        let body: String?
        let table: [[String]]
    }

    enum DocBlock: Sendable {
        case heading(level: Int, text: String)
        case paragraph(String)
        case bullets([String])
        case quote(String)
        case table([[String]])
    }

    struct SheetSpec: Sendable {
        let name: String
        let rows: [[String]]
    }

    // MARK: - Minimal PKZIP (STORE + CRC32 + UTF-8 filenames)

    private struct ZipEntry {
        let path: String
        let data: Data
    }

    private static let crc32Table: [UInt32] = (0..<256).map { i in
        var c = UInt32(i)
        for _ in 0..<8 {
            c = (c & 1) != 0 ? (0xEDB88320 ^ (c >> 1)) : (c >> 1)
        }
        return c
    }

    private static func crc32(_ data: Data) -> UInt32 {
        var crc: UInt32 = 0xFFFFFFFF
        for byte in data {
            let idx = Int((crc ^ UInt32(byte)) & 0xFF)
            crc = crc32Table[idx] ^ (crc >> 8)
        }
        return crc ^ 0xFFFFFFFF
    }

    private static func appendLE16(_ buf: inout Data, _ v: UInt16) {
        var le = v.littleEndian
        withUnsafeBytes(of: &le) { buf.append(contentsOf: $0) }
    }

    private static func appendLE32(_ buf: inout Data, _ v: UInt32) {
        var le = v.littleEndian
        withUnsafeBytes(of: &le) { buf.append(contentsOf: $0) }
    }

    static func buildArchive(_ entries: [(path: String, data: Data)]) -> Data {
        buildZip(entries.map { ZipEntry(path: $0.path, data: $0.data) })
    }

    private static func buildZip(_ entries: [ZipEntry]) -> Data {
        var out = Data()
        var central = Data()
        let dosTime: UInt16 = 0x0000
        let dosDate: UInt16 = 0x5421 // 2022-01-01
        let utf8Flag: UInt16 = 0x0800

        for entry in entries {
            let nameData = Data(entry.path.utf8)
            let checksum = crc32(entry.data)
            let size = UInt32(entry.data.count)
            let offset = UInt32(out.count)

            // Local file header
            appendLE32(&out, 0x04034B50)
            appendLE16(&out, 20)
            appendLE16(&out, utf8Flag)
            appendLE16(&out, 0) // STORE
            appendLE16(&out, dosTime)
            appendLE16(&out, dosDate)
            appendLE32(&out, checksum)
            appendLE32(&out, size)
            appendLE32(&out, size)
            appendLE16(&out, UInt16(nameData.count))
            appendLE16(&out, 0)
            out.append(nameData)
            out.append(entry.data)

            // Central directory header
            appendLE32(&central, 0x02014B50)
            appendLE16(&central, 20)
            appendLE16(&central, 20)
            appendLE16(&central, utf8Flag)
            appendLE16(&central, 0)
            appendLE16(&central, dosTime)
            appendLE16(&central, dosDate)
            appendLE32(&central, checksum)
            appendLE32(&central, size)
            appendLE32(&central, size)
            appendLE16(&central, UInt16(nameData.count))
            appendLE16(&central, 0)
            appendLE16(&central, 0)
            appendLE16(&central, 0)
            appendLE16(&central, 0)
            appendLE32(&central, 0)
            appendLE32(&central, offset)
            central.append(nameData)
        }

        let cdOffset = UInt32(out.count)
        let cdSize = UInt32(central.count)
        out.append(central)

        // End of central directory
        appendLE32(&out, 0x06054B50)
        appendLE16(&out, 0)
        appendLE16(&out, 0)
        appendLE16(&out, UInt16(entries.count))
        appendLE16(&out, UInt16(entries.count))
        appendLE32(&out, cdSize)
        appendLE32(&out, cdOffset)
        appendLE16(&out, 0)
        return out
    }

    private static func xmlEscape(_ raw: String) -> String {
        var out = ""
        out.reserveCapacity(raw.count)
        for scalar in raw.unicodeScalars {
            switch scalar.value {
            case 0x26: out += "&amp;"
            case 0x3C: out += "&lt;"
            case 0x3E: out += "&gt;"
            case 0x22: out += "&quot;"
            case 0x27: out += "&apos;"
            case 0x09, 0x0A, 0x0D: out.unicodeScalars.append(scalar)
            case 0x00...0x1F: continue
            default: out.unicodeScalars.append(scalar)
            }
        }
        return out
    }

    // MARK: - PPTX Builder (16:9 PresentationML)

    private struct PPTXThemePalette {
        let bg: String
        let accent: String
        let title: String
        let body: String
        let muted: String
        let tableHeaderBg: String
        let tableHeaderText: String
        let tableAltBg: String
        let border: String
    }

    private static func palette(for name: String) -> PPTXThemePalette {
        switch name.lowercased() {
        case "dark":
            return PPTXThemePalette(
                bg: "0F172A", accent: "38BDF8", title: "F8FAFC", body: "E2E8F0", muted: "94A3B8",
                tableHeaderBg: "1E3A8A", tableHeaderText: "FFFFFF", tableAltBg: "1E293B", border: "334155"
            )
        case "green":
            return PPTXThemePalette(
                bg: "F8FAFC", accent: "059669", title: "064E3B", body: "1F2937", muted: "64748B",
                tableHeaderBg: "059669", tableHeaderText: "FFFFFF", tableAltBg: "ECFDF5", border: "CBD5E1"
            )
        case "warm":
            return PPTXThemePalette(
                bg: "FFFBEB", accent: "D97706", title: "78350F", body: "292524", muted: "78716C",
                tableHeaderBg: "D97706", tableHeaderText: "FFFFFF", tableAltBg: "FEF3C7", border: "E7E5E4"
            )
        default:
            return PPTXThemePalette(
                bg: "F8FAFC", accent: "2563EB", title: "0F172A", body: "1E293B", muted: "64748B",
                tableHeaderBg: "2563EB", tableHeaderText: "FFFFFF", tableAltBg: "EFF6FF", border: "CBD5E1"
            )
        }
    }

    static func buildPPTX(title: String, theme: String, slides: [SlideSpec]) -> Data {
        let pal = palette(for: theme)
        var entries: [ZipEntry] = []

        var contentTypes = """
        <?xml version="1.0" encoding="UTF-8" standalone="yes"?>
        <Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
          <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
          <Default Extension="xml" ContentType="application/xml"/>
          <Override PartName="/ppt/presentation.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.presentation.main+xml"/>
          <Override PartName="/ppt/slideMasters/slideMaster1.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.slideMaster+xml"/>
          <Override PartName="/ppt/slideLayouts/slideLayout1.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.slideLayout+xml"/>
          <Override PartName="/ppt/theme/theme1.xml" ContentType="application/vnd.openxmlformats-officedocument.theme+xml"/>
        """
        for i in 1...slides.count {
            contentTypes += "\n  <Override PartName=\"/ppt/slides/slide\(i).xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.slide+xml\"/>"
        }
        contentTypes += "\n</Types>"
        entries.append(ZipEntry(path: "[Content_Types].xml", data: Data(contentTypes.utf8)))

        let rootRels = """
        <?xml version="1.0" encoding="UTF-8" standalone="yes"?>
        <Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
          <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="ppt/presentation.xml"/>
        </Relationships>
        """
        entries.append(ZipEntry(path: "_rels/.rels", data: Data(rootRels.utf8)))

        var slideIDList = ""
        var presRels = """
        <?xml version="1.0" encoding="UTF-8" standalone="yes"?>
        <Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
          <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideMaster" Target="slideMasters/slideMaster1.xml"/>
        """
        for i in 1...slides.count {
            let rid = "rId\(i + 1)"
            slideIDList += "    <p:sldId id=\"\(255 + i)\" r:id=\"\(rid)\"/>\n"
            presRels += "\n  <Relationship Id=\"\(rid)\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide\" Target=\"slides/slide\(i).xml\"/>"
        }
        presRels += "\n</Relationships>"

        let presentationXML = """
        <?xml version="1.0" encoding="UTF-8" standalone="yes"?>
        <p:presentation xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main">
          <p:sldMasterIdLst>
            <p:sldMasterId id="2147483648" r:id="rId1"/>
          </p:sldMasterIdLst>
          <p:sldIdLst>
        \(slideIDList)  </p:sldIdLst>
          <p:sldSz cx="12192000" cy="6858000" type="screen16x9"/>
          <p:notesSz cx="6858000" cy="9144000"/>
        </p:presentation>
        """
        entries.append(ZipEntry(path: "ppt/presentation.xml", data: Data(presentationXML.utf8)))
        entries.append(ZipEntry(path: "ppt/_rels/presentation.xml.rels", data: Data(presRels.utf8)))

        let themeXML = """
        <?xml version="1.0" encoding="UTF-8" standalone="yes"?>
        <a:theme xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" name="MiaoTheme">
          <a:themeElements>
            <a:clrScheme name="Miao">
              <a:dk1><a:srgbClr val="0F172A"/></a:dk1>
              <a:lt1><a:srgbClr val="FFFFFF"/></a:lt1>
              <a:dk2><a:srgbClr val="1E293B"/></a:dk2>
              <a:lt2><a:srgbClr val="F8FAFC"/></a:lt2>
              <a:accent1><a:srgbClr val="\(pal.accent)"/></a:accent1>
              <a:accent2><a:srgbClr val="0EA5E9"/></a:accent2>
              <a:accent3><a:srgbClr val="10B981"/></a:accent3>
              <a:accent4><a:srgbClr val="F59E0B"/></a:accent4>
              <a:accent5><a:srgbClr val="8B5CF6"/></a:accent5>
              <a:accent6><a:srgbClr val="EC4899"/></a:accent6>
              <a:hlink><a:srgbClr val="2563EB"/></a:hlink>
              <a:folHlink><a:srgbClr val="7C3AED"/></a:folHlink>
            </a:clrScheme>
            <a:fontScheme name="Miao">
              <a:majorFont><a:latin typeface="Helvetica Neue"/><a:ea typeface="PingFang SC"/><a:cs typeface="Helvetica Neue"/></a:majorFont>
              <a:minorFont><a:latin typeface="Helvetica Neue"/><a:ea typeface="PingFang SC"/><a:cs typeface="Helvetica Neue"/></a:minorFont>
            </a:fontScheme>
            <a:fmtScheme name="Miao">
              <a:fillStyleLst><a:solidFill><a:schemeClr val="phClr"/></a:solidFill><a:solidFill><a:schemeClr val="phClr"/></a:solidFill><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:fillStyleLst>
              <a:lnStyleLst><a:ln w="9525"><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:ln><a:ln w="9525"><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:ln><a:ln w="9525"><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:ln></a:lnStyleLst>
              <a:effectStyleLst><a:effectStyle><a:effectLst/></a:effectStyle><a:effectStyle><a:effectLst/></a:effectStyle><a:effectStyle><a:effectLst/></a:effectStyle></a:effectStyleLst>
              <a:bgFillStyleLst><a:solidFill><a:schemeClr val="phClr"/></a:solidFill><a:solidFill><a:schemeClr val="phClr"/></a:solidFill><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:bgFillStyleLst>
            </a:fmtScheme>
          </a:themeElements>
        </a:theme>
        """
        entries.append(ZipEntry(path: "ppt/theme/theme1.xml", data: Data(themeXML.utf8)))

        let slideMasterXML = """
        <?xml version="1.0" encoding="UTF-8" standalone="yes"?>
        <p:sldMaster xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main">
          <p:cSld><p:spTree><p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/></p:spTree></p:cSld>
          <p:clrMap bg1="lt1" tx1="dk1" bg2="lt2" tx2="dk2" accent1="accent1" accent2="accent2" accent3="accent3" accent4="accent4" accent5="accent5" accent6="accent6" hlink="hlink" folHlink="folHlink"/>
          <p:sldLayoutIdLst><p:sldLayoutId id="2147483649" r:id="rId1"/></p:sldLayoutIdLst>
        </p:sldMaster>
        """
        let slideMasterRels = """
        <?xml version="1.0" encoding="UTF-8" standalone="yes"?>
        <Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
          <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideLayout" Target="../slideLayouts/slideLayout1.xml"/>
          <Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/theme" Target="../theme/theme1.xml"/>
        </Relationships>
        """
        entries.append(ZipEntry(path: "ppt/slideMasters/slideMaster1.xml", data: Data(slideMasterXML.utf8)))
        entries.append(ZipEntry(path: "ppt/slideMasters/_rels/slideMaster1.xml.rels", data: Data(slideMasterRels.utf8)))

        let slideLayoutXML = """
        <?xml version="1.0" encoding="UTF-8" standalone="yes"?>
        <p:sldLayout xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" type="blank">
          <p:cSld name="Blank"><p:spTree><p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/></p:spTree></p:cSld>
        </p:sldLayout>
        """
        let slideLayoutRels = """
        <?xml version="1.0" encoding="UTF-8" standalone="yes"?>
        <Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
          <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideMaster" Target="../slideMasters/slideMaster1.xml"/>
        </Relationships>
        """
        entries.append(ZipEntry(path: "ppt/slideLayouts/slideLayout1.xml", data: Data(slideLayoutXML.utf8)))
        entries.append(ZipEntry(path: "ppt/slideLayouts/_rels/slideLayout1.xml.rels", data: Data(slideLayoutRels.utf8)))

        let slideRels = """
        <?xml version="1.0" encoding="UTF-8" standalone="yes"?>
        <Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
          <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideLayout" Target="../slideLayouts/slideLayout1.xml"/>
        </Relationships>
        """

        for (idx, slide) in slides.enumerated() {
            let xml = renderSlideXML(slide: slide, index: idx, total: slides.count, deckTitle: title, palette: pal)
            entries.append(ZipEntry(path: "ppt/slides/slide\(idx + 1).xml", data: Data(xml.utf8)))
            entries.append(ZipEntry(path: "ppt/slides/_rels/slide\(idx + 1).xml.rels", data: Data(slideRels.utf8)))
        }

        return buildZip(entries)
    }

    private static func pptxTextBox(
        id: Int, name: String, x: Int, y: Int, cx: Int, cy: Int, paragraphsXML: String
    ) -> String {
        """
        <p:sp>
          <p:nvSpPr><p:cNvPr id="\(id)" name="\(xmlEscape(name))"/><p:cNvSpPr txBox="1"/><p:nvPr/></p:nvSpPr>
          <p:spPr>
            <a:xfrm><a:off x="\(x)" y="\(y)"/><a:ext cx="\(cx)" cy="\(cy)"/></a:xfrm>
            <a:prstGeom prst="rect"><a:avLst/></a:prstGeom>
            <a:noFill/>
          </p:spPr>
          <p:txBody>
            <a:bodyPr wrap="square" lIns="91440" tIns="45720" rIns="91440" bIns="45720"/>
            <a:lstStyle/>
            \(paragraphsXML)
          </p:txBody>
        </p:sp>
        """
    }

    private static func pptxRect(id: Int, name: String, x: Int, y: Int, cx: Int, cy: Int, fillHex: String) -> String {
        """
        <p:sp>
          <p:nvSpPr><p:cNvPr id="\(id)" name="\(xmlEscape(name))"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr>
          <p:spPr>
            <a:xfrm><a:off x="\(x)" y="\(y)"/><a:ext cx="\(cx)" cy="\(cy)"/></a:xfrm>
            <a:prstGeom prst="rect"><a:avLst/></a:prstGeom>
            <a:solidFill><a:srgbClr val="\(fillHex)"/></a:solidFill>
            <a:ln><a:noFill/></a:ln>
          </p:spPr>
        </p:sp>
        """
    }

    private static func renderSlideXML(
        slide: SlideSpec, index: Int, total: Int, deckTitle: String, palette pal: PPTXThemePalette
    ) -> String {
        let isCover = (index == 0 && slide.bullets.isEmpty && slide.table.isEmpty && slide.body == nil)
        var shapes = ""
        var nextID = 2

        if isCover {
            // Left vertical accent stripe
            shapes += pptxRect(id: nextID, name: "AccentBar", x: 0, y: 0, cx: 280000, cy: 6858000, fillHex: pal.accent)
            nextID += 1
            let titlePara = """
            <a:p><a:pPr algn="l"/><a:r><a:rPr lang="zh-CN" sz="4400" b="1"><a:solidFill><a:srgbClr val="\(pal.title)"/></a:solidFill><a:latin typeface="Helvetica Neue"/><a:ea typeface="PingFang SC"/></a:rPr><a:t>\(xmlEscape(slide.title))</a:t></a:r></a:p>
            """
            shapes += pptxTextBox(id: nextID, name: "Title", x: 960000, y: 2100000, cx: 10200000, cy: 1600000, paragraphsXML: titlePara)
            nextID += 1
            if let subtitle = slide.subtitle, !subtitle.isEmpty {
                let subPara = """
                <a:p><a:pPr algn="l"/><a:r><a:rPr lang="zh-CN" sz="2200"><a:solidFill><a:srgbClr val="\(pal.muted)"/></a:solidFill><a:latin typeface="Helvetica Neue"/><a:ea typeface="PingFang SC"/></a:rPr><a:t>\(xmlEscape(subtitle))</a:t></a:r></a:p>
                """
                shapes += pptxTextBox(id: nextID, name: "Subtitle", x: 960000, y: 3800000, cx: 10200000, cy: 1100000, paragraphsXML: subPara)
                nextID += 1
            }
        } else {
            // Top accent bar
            shapes += pptxRect(id: nextID, name: "TopBar", x: 0, y: 0, cx: 12192000, cy: 110000, fillHex: pal.accent)
            nextID += 1
            // Slide title
            let titlePara = """
            <a:p><a:pPr algn="l"/><a:r><a:rPr lang="zh-CN" sz="3000" b="1"><a:solidFill><a:srgbClr val="\(pal.title)"/></a:solidFill><a:latin typeface="Helvetica Neue"/><a:ea typeface="PingFang SC"/></a:rPr><a:t>\(xmlEscape(slide.title))</a:t></a:r></a:p>
            """
            shapes += pptxTextBox(id: nextID, name: "Title", x: 720000, y: 380000, cx: 10750000, cy: 860000, paragraphsXML: titlePara)
            nextID += 1

            var contentY = 1380000
            if let subtitle = slide.subtitle, !subtitle.isEmpty {
                let subPara = """
                <a:p><a:pPr algn="l"/><a:r><a:rPr lang="zh-CN" sz="1800"><a:solidFill><a:srgbClr val="\(pal.muted)"/></a:solidFill><a:latin typeface="Helvetica Neue"/><a:ea typeface="PingFang SC"/></a:rPr><a:t>\(xmlEscape(subtitle))</a:t></a:r></a:p>
                """
                shapes += pptxTextBox(id: nextID, name: "Subtitle", x: 720000, y: contentY, cx: 10750000, cy: 520000, paragraphsXML: subPara)
                nextID += 1
                contentY += 560000
            }

            let hasTable = !slide.table.isEmpty
            let textHeight = hasTable ? 1900000 : (6200000 - contentY)
            var bodyParas = ""
            if let body = slide.body, !body.isEmpty {
                for line in body.components(separatedBy: .newlines) where !line.trimmingCharacters(in: .whitespaces).isEmpty {
                    bodyParas += """
                    <a:p><a:pPr algn="l"><a:spcAft><a:spcPts val="1000"/></a:spcAft></a:pPr><a:r><a:rPr lang="zh-CN" sz="1900"><a:solidFill><a:srgbClr val="\(pal.body)"/></a:solidFill><a:latin typeface="Helvetica Neue"/><a:ea typeface="PingFang SC"/></a:rPr><a:t>\(xmlEscape(line))</a:t></a:r></a:p>
                    """
                }
            }
            for bullet in slide.bullets {
                bodyParas += """
                <a:p><a:pPr marL="342900" indent="-228600"><a:spcAft><a:spcPts val="1200"/></a:spcAft><a:buClr><a:srgbClr val="\(pal.accent)"/></a:buClr><a:buChar char="•"/></a:pPr><a:r><a:rPr lang="zh-CN" sz="2000"><a:solidFill><a:srgbClr val="\(pal.body)"/></a:solidFill><a:latin typeface="Helvetica Neue"/><a:ea typeface="PingFang SC"/></a:rPr><a:t>\(xmlEscape(bullet))</a:t></a:r></a:p>
                """
            }
            if !bodyParas.isEmpty {
                shapes += pptxTextBox(id: nextID, name: "Body", x: 720000, y: contentY, cx: 10750000, cy: max(900000, textHeight), paragraphsXML: bodyParas)
                nextID += 1
                contentY += hasTable ? 1950000 : textHeight
            }

            if hasTable {
                let colCount = max(1, slide.table.map(\.count).max() ?? 1)
                let tableW = 10750000
                let colW = tableW / colCount
                let rowH = min(560000, max(360000, (6150000 - contentY) / max(1, slide.table.count)))
                let tableH = rowH * slide.table.count
                var gridCols = ""
                for _ in 0..<colCount { gridCols += "<a:gridCol w=\"\(colW)\"/>" }
                var rowsXML = ""
                for (rIdx, row) in slide.table.enumerated() {
                    let isHeader = rIdx == 0
                    let fill = isHeader ? pal.tableHeaderBg : (rIdx % 2 == 1 ? pal.bg : pal.tableAltBg)
                    let txtColor = isHeader ? pal.tableHeaderText : pal.body
                    var cellsXML = ""
                    for cIdx in 0..<colCount {
                        let cellVal = cIdx < row.count ? row[cIdx] : ""
                        cellsXML += """
                        <a:tc><a:txBody><a:bodyPr/><a:lstStyle/><a:p><a:pPr algn="l"/><a:r><a:rPr lang="zh-CN" sz="1500"\(isHeader ? " b=\"1\"" : "")><a:solidFill><a:srgbClr val="\(txtColor)"/></a:solidFill><a:latin typeface="Helvetica Neue"/><a:ea typeface="PingFang SC"/></a:rPr><a:t>\(xmlEscape(cellVal))</a:t></a:r></a:p></a:txBody><a:tcPr marL="91440" marR="91440" marT="45720" marB="45720"><a:lnL w="6350"><a:solidFill><a:srgbClr val="\(pal.border)"/></a:solidFill></a:lnL><a:lnR w="6350"><a:solidFill><a:srgbClr val="\(pal.border)"/></a:solidFill></a:lnR><a:lnT w="6350"><a:solidFill><a:srgbClr val="\(pal.border)"/></a:solidFill></a:lnT><a:lnB w="6350"><a:solidFill><a:srgbClr val="\(pal.border)"/></a:solidFill></a:lnB><a:solidFill><a:srgbClr val="\(fill)"/></a:solidFill></a:tcPr></a:tc>
                        """
                    }
                    rowsXML += "<a:tr h=\"\(rowH)\">\(cellsXML)</a:tr>"
                }
                shapes += """
                <p:graphicFrame>
                  <p:nvGraphicFramePr><p:cNvPr id="\(nextID)" name="Table"/><p:cNvGraphicFramePr><a:graphicFrameLocks noGrp="1"/></p:cNvGraphicFramePr><p:nvPr/></p:nvGraphicFramePr>
                  <p:xfrm><a:off x="720000" y="\(contentY)"/><a:ext cx="\(tableW)" cy="\(tableH)"/></p:xfrm>
                  <a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/table"><a:tbl><a:tblPr firstRow="1" bandRow="1"/><a:tblGrid>\(gridCols)</a:tblGrid>\(rowsXML)</a:tbl></a:graphicData></a:graphic>
                </p:graphicFrame>
                """
                nextID += 1
            }

            // Footer
            let footerText = "\(deckTitle)   ·   \(index + 1) / \(total)"
            let footerPara = """
            <a:p><a:pPr algn="r"/><a:r><a:rPr lang="zh-CN" sz="1100"><a:solidFill><a:srgbClr val="\(pal.muted)"/></a:solidFill><a:latin typeface="Helvetica Neue"/><a:ea typeface="PingFang SC"/></a:rPr><a:t>\(xmlEscape(footerText))</a:t></a:r></a:p>
            """
            shapes += pptxTextBox(id: nextID, name: "Footer", x: 720000, y: 6340000, cx: 10750000, cy: 360000, paragraphsXML: footerPara)
        }

        return """
        <?xml version="1.0" encoding="UTF-8" standalone="yes"?>
        <p:sld xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main">
          <p:cSld>
            <p:bg><p:bgPr><a:solidFill><a:srgbClr val="\(pal.bg)"/></a:solidFill><a:effectLst/></p:bgPr></p:bg>
            <p:spTree>
              <p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr>
              <p:grpSpPr/>
              \(shapes)
            </p:spTree>
          </p:cSld>
        </p:sld>
        """
    }

    // MARK: - DOCX Builder (WordprocessingML)

    static func parseMarkdownBlocks(_ markdown: String) -> [DocBlock] {
        var blocks: [DocBlock] = []
        let lines = markdown.components(separatedBy: .newlines)
        var i = 0
        while i < lines.count {
            let trimmed = lines[i].trimmingCharacters(in: .whitespaces)
            if trimmed.isEmpty { i += 1; continue }
            if trimmed.hasPrefix("### ") {
                blocks.append(.heading(level: 3, text: String(trimmed.dropFirst(4))))
                i += 1
            } else if trimmed.hasPrefix("## ") {
                blocks.append(.heading(level: 2, text: String(trimmed.dropFirst(3))))
                i += 1
            } else if trimmed.hasPrefix("# ") {
                blocks.append(.heading(level: 1, text: String(trimmed.dropFirst(2))))
                i += 1
            } else if trimmed.hasPrefix("> ") {
                blocks.append(.quote(String(trimmed.dropFirst(2))))
                i += 1
            } else if trimmed.hasPrefix("- ") || trimmed.hasPrefix("* ") || trimmed.hasPrefix("• ") {
                var items: [String] = []
                while i < lines.count {
                    let cur = lines[i].trimmingCharacters(in: .whitespaces)
                    if cur.hasPrefix("- ") || cur.hasPrefix("* ") || cur.hasPrefix("• ") {
                        items.append(String(cur.dropFirst(2)).trimmingCharacters(in: .whitespaces))
                        i += 1
                    } else { break }
                }
                blocks.append(.bullets(items))
            } else if trimmed.hasPrefix("|") && trimmed.hasSuffix("|") {
                var rows: [[String]] = []
                while i < lines.count {
                    let cur = lines[i].trimmingCharacters(in: .whitespaces)
                    guard cur.hasPrefix("|") else { break }
                    let cols = cur.split(separator: "|", omittingEmptySubsequences: false)
                        .map { $0.trimmingCharacters(in: .whitespaces) }
                        .filter { !$0.isEmpty }
                    let isSeparator = !cols.isEmpty && cols.allSatisfy { col in
                        col.allSatisfy { $0 == "-" || $0 == ":" || $0 == " " }
                    }
                    if !isSeparator && !cols.isEmpty { rows.append(cols) }
                    i += 1
                }
                if !rows.isEmpty { blocks.append(.table(rows)) }
            } else {
                var paraLines: [String] = []
                while i < lines.count {
                    let cur = lines[i].trimmingCharacters(in: .whitespaces)
                    if cur.isEmpty || cur.hasPrefix("#") || cur.hasPrefix("- ") || cur.hasPrefix("* ") || cur.hasPrefix("> ") || cur.hasPrefix("|") {
                        break
                    }
                    paraLines.append(cur)
                    i += 1
                }
                blocks.append(.paragraph(paraLines.joined(separator: " ")))
            }
        }
        return blocks
    }

    static func buildDOCX(title: String?, blocks: [DocBlock]) -> Data {
        let contentTypes = """
        <?xml version="1.0" encoding="UTF-8" standalone="yes"?>
        <Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
          <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
          <Default Extension="xml" ContentType="application/xml"/>
          <Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/>
          <Override PartName="/word/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml"/>
        </Types>
        """
        let rootRels = """
        <?xml version="1.0" encoding="UTF-8" standalone="yes"?>
        <Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
          <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/>
        </Relationships>
        """
        let docRels = """
        <?xml version="1.0" encoding="UTF-8" standalone="yes"?>
        <Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
          <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/>
        </Relationships>
        """
        let stylesXML = """
        <?xml version="1.0" encoding="UTF-8" standalone="yes"?>
        <w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
          <w:style w:type="paragraph" w:default="1" w:styleId="Normal">
            <w:name w:val="Normal"/>
            <w:pPr><w:spacing w:after="140" w:line="320" w:lineRule="auto"/></w:pPr>
            <w:rPr><w:rFonts w:ascii="Calibri" w:hAnsi="Calibri" w:eastAsia="PingFang SC"/><w:color w:val="1E293B"/><w:sz w:val="22"/></w:rPr>
          </w:style>
          <w:style w:type="paragraph" w:styleId="Title">
            <w:name w:val="Title"/>
            <w:pPr><w:spacing w:before="80" w:after="240"/></w:pPr>
            <w:rPr><w:rFonts w:ascii="Calibri" w:hAnsi="Calibri" w:eastAsia="PingFang SC"/><w:b/><w:color w:val="0F172A"/><w:sz w:val="44"/></w:rPr>
          </w:style>
          <w:style w:type="paragraph" w:styleId="Heading1">
            <w:name w:val="heading 1"/>
            <w:pPr><w:spacing w:before="280" w:after="120"/></w:pPr>
            <w:rPr><w:rFonts w:ascii="Calibri" w:hAnsi="Calibri" w:eastAsia="PingFang SC"/><w:b/><w:color w:val="1D4ED8"/><w:sz w:val="32"/></w:rPr>
          </w:style>
          <w:style w:type="paragraph" w:styleId="Heading2">
            <w:name w:val="heading 2"/>
            <w:pPr><w:spacing w:before="220" w:after="100"/></w:pPr>
            <w:rPr><w:rFonts w:ascii="Calibri" w:hAnsi="Calibri" w:eastAsia="PingFang SC"/><w:b/><w:color w:val="0F172A"/><w:sz w:val="26"/></w:rPr>
          </w:style>
          <w:style w:type="paragraph" w:styleId="Heading3">
            <w:name w:val="heading 3"/>
            <w:pPr><w:spacing w:before="180" w:after="80"/></w:pPr>
            <w:rPr><w:rFonts w:ascii="Calibri" w:hAnsi="Calibri" w:eastAsia="PingFang SC"/><w:b/><w:color w:val="334155"/><w:sz w:val="24"/></w:rPr>
          </w:style>
        </w:styles>
        """

        var bodyXML = ""
        if let title, !title.isEmpty {
            bodyXML += "<w:p><w:pPr><w:pStyle w:val=\"Title\"/></w:pPr><w:r><w:t>\(xmlEscape(title))</w:t></w:r></w:p>\n"
        }
        for block in blocks {
            switch block {
            case .heading(let level, let text):
                let style = "Heading\(max(1, min(3, level)))"
                bodyXML += "<w:p><w:pPr><w:pStyle w:val=\"\(style)\"/></w:pPr><w:r><w:t>\(xmlEscape(text))</w:t></w:r></w:p>\n"
            case .paragraph(let text):
                bodyXML += "<w:p><w:r><w:t xml:space=\"preserve\">\(xmlEscape(text))</w:t></w:r></w:p>\n"
            case .bullets(let items):
                for item in items {
                    bodyXML += "<w:p><w:pPr><w:ind w:left=\"420\" w:hanging=\"220\"/><w:spacing w:after=\"100\"/></w:pPr><w:r><w:rPr><w:b/><w:color w:val=\"2563EB\"/></w:rPr><w:t xml:space=\"preserve\">• </w:t></w:r><w:r><w:t xml:space=\"preserve\">\(xmlEscape(item))</w:t></w:r></w:p>\n"
                }
            case .quote(let text):
                bodyXML += "<w:p><w:pPr><w:pBdr><w:left w:val=\"single\" w:sz=\"18\" w:space=\"10\" w:color=\"2563EB\"/></w:pBdr><w:shd w:val=\"clear\" w:fill=\"F1F5F9\"/><w:ind w:left=\"300\"/><w:spacing w:before=\"120\" w:after=\"160\"/></w:pPr><w:r><w:rPr><w:i/><w:color w:val=\"475569\"/></w:rPr><w:t xml:space=\"preserve\">\(xmlEscape(text))</w:t></w:r></w:p>\n"
            case .table(let rows):
                let colCount = max(1, rows.map(\.count).max() ?? 1)
                let colWidth = 9026 / colCount
                var rowsXML = ""
                for (rIdx, row) in rows.enumerated() {
                    let isHeader = rIdx == 0
                    var cellsXML = ""
                    for cIdx in 0..<colCount {
                        let cell = cIdx < row.count ? row[cIdx] : ""
                        let shd = isHeader ? "<w:shd w:val=\"clear\" w:fill=\"DBEAFE\"/>" : (rIdx % 2 == 0 ? "<w:shd w:val=\"clear\" w:fill=\"F8FAFC\"/>" : "")
                        let rPr = isHeader ? "<w:rPr><w:b/><w:color w:val=\"1E3A8A\"/></w:rPr>" : ""
                        cellsXML += "<w:tc><w:tcPr><w:tcW w:w=\"\(colWidth)\" w:type=\"dxa\"/>\(shd)</w:tcPr><w:p><w:pPr><w:spacing w:before=\"60\" w:after=\"60\"/></w:pPr><w:r>\(rPr)<w:t xml:space=\"preserve\">\(xmlEscape(cell))</w:t></w:r></w:p></w:tc>"
                    }
                    rowsXML += "<w:tr>\(cellsXML)</w:tr>"
                }
                bodyXML += """
                <w:tbl>
                  <w:tblPr>
                    <w:tblW w:w="9026" w:type="dxa"/>
                    <w:tblBorders>
                      <w:top w:val="single" w:sz="4" w:space="0" w:color="CBD5E1"/>
                      <w:left w:val="single" w:sz="4" w:space="0" w:color="CBD5E1"/>
                      <w:bottom w:val="single" w:sz="4" w:space="0" w:color="CBD5E1"/>
                      <w:right w:val="single" w:sz="4" w:space="0" w:color="CBD5E1"/>
                      <w:insideH w:val="single" w:sz="4" w:space="0" w:color="CBD5E1"/>
                      <w:insideV w:val="single" w:sz="4" w:space="0" w:color="CBD5E1"/>
                    </w:tblBorders>
                    <w:tblCellMar><w:top w:w="80" w:type="dxa"/><w:left w:w="120" w:type="dxa"/><w:bottom w:w="80" w:type="dxa"/><w:right w:w="120" w:type="dxa"/></w:tblCellMar>
                  </w:tblPr>
                  \(rowsXML)
                </w:tbl>
                <w:p/>
                """
            }
        }

        let documentXML = """
        <?xml version="1.0" encoding="UTF-8" standalone="yes"?>
        <w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
          <w:body>
            \(bodyXML)
            <w:sectPr><w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440"/></w:sectPr>
          </w:body>
        </w:document>
        """

        return buildZip([
            ZipEntry(path: "[Content_Types].xml", data: Data(contentTypes.utf8)),
            ZipEntry(path: "_rels/.rels", data: Data(rootRels.utf8)),
            ZipEntry(path: "word/_rels/document.xml.rels", data: Data(docRels.utf8)),
            ZipEntry(path: "word/styles.xml", data: Data(stylesXML.utf8)),
            ZipEntry(path: "word/document.xml", data: Data(documentXML.utf8)),
        ])
    }

    // MARK: - XLSX Builder (SpreadsheetML)

    private static func excelColumnName(_ zeroBased: Int) -> String {
        var n = zeroBased + 1
        var chars: [Character] = []
        while n > 0 {
            let rem = (n - 1) % 26
            chars.append(Character(UnicodeScalar(65 + rem)!))
            n = (n - 1) / 26
        }
        return String(chars.reversed())
    }

    private static func sanitizeSheetName(_ raw: String, fallback: String) -> String {
        let forbidden = CharacterSet(charactersIn: "\\/?*[]:")
        let cleaned = raw.components(separatedBy: forbidden).joined().trimmingCharacters(in: .whitespacesAndNewlines)
        let limited = String(cleaned.prefix(31))
        return limited.isEmpty ? fallback : limited
    }

    static func buildXLSX(sheets: [SheetSpec]) -> Data {
        var entries: [ZipEntry] = []

        var contentTypes = """
        <?xml version="1.0" encoding="UTF-8" standalone="yes"?>
        <Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
          <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
          <Default Extension="xml" ContentType="application/xml"/>
          <Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/>
          <Override PartName="/xl/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml"/>
        """
        for i in 1...sheets.count {
            contentTypes += "\n  <Override PartName=\"/xl/worksheets/sheet\(i).xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml\"/>"
        }
        contentTypes += "\n</Types>"
        entries.append(ZipEntry(path: "[Content_Types].xml", data: Data(contentTypes.utf8)))

        let rootRels = """
        <?xml version="1.0" encoding="UTF-8" standalone="yes"?>
        <Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
          <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/>
        </Relationships>
        """
        entries.append(ZipEntry(path: "_rels/.rels", data: Data(rootRels.utf8)))

        var sheetsTag = ""
        var wbRels = """
        <?xml version="1.0" encoding="UTF-8" standalone="yes"?>
        <Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
          <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/>
        """
        var usedNames = Set<String>()
        for (idx, sheet) in sheets.enumerated() {
            var name = sanitizeSheetName(sheet.name, fallback: "Sheet\(idx + 1)")
            if !usedNames.insert(name.lowercased()).inserted {
                name = sanitizeSheetName("\(name.prefix(27))_\(idx + 1)", fallback: "Sheet\(idx + 1)")
            }
            let rid = "rId\(idx + 2)"
            sheetsTag += "    <sheet name=\"\(xmlEscape(name))\" sheetId=\"\(idx + 1)\" r:id=\"\(rid)\"/>\n"
            wbRels += "\n  <Relationship Id=\"\(rid)\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet\" Target=\"worksheets/sheet\(idx + 1).xml\"/>"
        }
        wbRels += "\n</Relationships>"

        let workbookXML = """
        <?xml version="1.0" encoding="UTF-8" standalone="yes"?>
        <workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
          <sheets>
        \(sheetsTag)  </sheets>
        </workbook>
        """
        entries.append(ZipEntry(path: "xl/workbook.xml", data: Data(workbookXML.utf8)))
        entries.append(ZipEntry(path: "xl/_rels/workbook.xml.rels", data: Data(wbRels.utf8)))

        let stylesXML = """
        <?xml version="1.0" encoding="UTF-8" standalone="yes"?>
        <styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
          <fonts count="2">
            <font><sz val="11"/><color rgb="FF1E293B"/><name val="PingFang SC"/></font>
            <font><b/><sz val="11"/><color rgb="FF1E3A8A"/><name val="PingFang SC"/></font>
          </fonts>
          <fills count="3">
            <fill><patternFill patternType="none"/></fill>
            <fill><patternFill patternType="gray125"/></fill>
            <fill><patternFill patternType="solid"><fgColor rgb="FFDBEAFE"/><bgColor indexed="64"/></patternFill></fill>
          </fills>
          <borders count="2">
            <border><left/><right/><top/><bottom/><diagonal/></border>
            <border>
              <left style="thin"><color rgb="FFCBD5E1"/></left>
              <right style="thin"><color rgb="FFCBD5E1"/></right>
              <top style="thin"><color rgb="FFCBD5E1"/></top>
              <bottom style="thin"><color rgb="FFCBD5E1"/></bottom>
              <diagonal/>
            </border>
          </borders>
          <cellStyleXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellStyleXfs>
          <cellXfs count="3">
            <xf numFmtId="0" fontId="0" fillId="0" borderId="0" xfId="0"/>
            <xf numFmtId="0" fontId="1" fillId="2" borderId="1" xfId="0" applyFont="1" applyFill="1" applyBorder="1"/>
            <xf numFmtId="0" fontId="0" fillId="0" borderId="1" xfId="0" applyBorder="1"/>
          </cellXfs>
        </styleSheet>
        """
        entries.append(ZipEntry(path: "xl/styles.xml", data: Data(stylesXML.utf8)))

        for (idx, sheet) in sheets.enumerated() {
            let maxCols = sheet.rows.map(\.count).max() ?? 0
            var colWidths = Array(repeating: 10.0, count: maxCols)
            for row in sheet.rows {
                for (cIdx, val) in row.enumerated() {
                    let displayWidth = val.unicodeScalars.reduce(0.0) { $0 + ($1.value > 0x7F ? 2.0 : 1.1) }
                    colWidths[cIdx] = max(colWidths[cIdx], min(42.0, displayWidth + 4.0))
                }
            }
            var colsXML = ""
            if maxCols > 0 {
                colsXML = "<cols>"
                for (cIdx, width) in colWidths.enumerated() {
                    colsXML += "<col min=\"\(cIdx + 1)\" max=\"\(cIdx + 1)\" width=\"\(String(format: "%.1f", width))\" customWidth=\"1\"/>"
                }
                colsXML += "</cols>"
            }

            var rowsXML = ""
            for (rIdx, row) in sheet.rows.enumerated() {
                let rowNum = rIdx + 1
                let styleID = rIdx == 0 ? 1 : 2
                var cellsXML = ""
                for (cIdx, rawVal) in row.enumerated() {
                    let ref = "\(excelColumnName(cIdx))\(rowNum)"
                    let trimmed = rawVal.trimmingCharacters(in: .whitespacesAndNewlines)
                    if trimmed.hasPrefix("=") && trimmed.count > 1 {
                        let formula = String(trimmed.dropFirst())
                        cellsXML += "<c r=\"\(ref)\" s=\"\(styleID)\"><f>\(xmlEscape(formula))</f></c>"
                    } else if rIdx > 0, let num = Double(trimmed), num.isFinite, !trimmed.isEmpty,
                              !(trimmed.hasPrefix("0") && trimmed.count > 1 && !trimmed.hasPrefix("0.")) {
                        cellsXML += "<c r=\"\(ref)\" s=\"\(styleID)\"><v>\(trimmed)</v></c>"
                    } else {
                        cellsXML += "<c r=\"\(ref)\" s=\"\(styleID)\" t=\"inlineStr\"><is><t>\(xmlEscape(rawVal))</t></is></c>"
                    }
                }
                rowsXML += "<row r=\"\(rowNum)\">\(cellsXML)</row>\n"
            }

            let sheetXML = """
            <?xml version="1.0" encoding="UTF-8" standalone="yes"?>
            <worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
              \(colsXML)
              <sheetData>
                \(rowsXML)
              </sheetData>
            </worksheet>
            """
            entries.append(ZipEntry(path: "xl/worksheets/sheet\(idx + 1).xml", data: Data(sheetXML.utf8)))
        }

        return buildZip(entries)
    }

    // MARK: - Native Paginated A4 & Image PDF Builder

    @MainActor
    static func buildPDF(title: String?, content: String, images: [UIImage] = [], pageSize: String = "a4") -> Data {
        let pageRect = CGRect(x: 0, y: 0, width: 595, height: 842) // A4 portrait
        let landscapeRect = CGRect(x: 0, y: 0, width: 842, height: 595) // A4 landscape
        let margin: CGFloat = 52
        let contentWidth = pageRect.width - margin * 2
        let footerY = pageRect.height - 34
        let maxBodyY = pageRect.height - 62

        let trimmedContent = content.trimmingCharacters(in: .whitespacesAndNewlines)
        let hasText = !trimmedContent.isEmpty || (title?.isEmpty == false && images.isEmpty)

        let renderer = UIGraphicsPDFRenderer(bounds: pageRect)
        return renderer.pdfData { ctx in
            var pageNum = 0
            var cursorY: CGFloat = margin

            func startPage() {
                ctx.beginPage(withBounds: pageRect, pageInfo: [:])
                pageNum += 1
                cursorY = margin
                let footerAttr: [NSAttributedString.Key: Any] = [
                    .font: UIFont.systemFont(ofSize: 9.5),
                    .foregroundColor: UIColor.secondaryLabel,
                ]
                let label = "第 \(pageNum) 页" as NSString
                let size = label.size(withAttributes: footerAttr)
                label.draw(at: CGPoint(x: (pageRect.width - size.width) / 2, y: footerY), withAttributes: footerAttr)
            }

            func drawText(_ text: String, font: UIFont, color: UIColor, indent: CGFloat = 0, spacingAfter: CGFloat = 8) {
                let paragraph = NSMutableParagraphStyle()
                paragraph.lineSpacing = 4
                let attrs: [NSAttributedString.Key: Any] = [
                    .font: font,
                    .foregroundColor: color,
                    .paragraphStyle: paragraph,
                ]
                let ns = text as NSString
                let width = max(80, contentWidth - indent)
                let rect = ns.boundingRect(
                    with: CGSize(width: width, height: .greatestFiniteMagnitude),
                    options: [.usesLineFragmentOrigin, .usesFontLeading],
                    attributes: attrs,
                    context: nil
                )
                let height = ceil(rect.height)
                if cursorY + height > maxBodyY && cursorY > margin + 20 {
                    startPage()
                }
                ns.draw(in: CGRect(x: margin + indent, y: cursorY, width: width, height: height + 4), withAttributes: attrs)
                cursorY += height + spacingAfter
            }

            if hasText {
                startPage()
                if let title, !title.isEmpty {
                    drawText(title, font: .boldSystemFont(ofSize: 22), color: .label, spacingAfter: 16)
                }
                for rawLine in content.components(separatedBy: .newlines) {
                    let trimmed = rawLine.trimmingCharacters(in: .whitespaces)
                    if trimmed.isEmpty {
                        cursorY += 6
                        continue
                    }
                    if trimmed.hasPrefix("### ") {
                        drawText(String(trimmed.dropFirst(4)), font: .boldSystemFont(ofSize: 13.5), color: .label, spacingAfter: 6)
                    } else if trimmed.hasPrefix("## ") {
                        cursorY += 4
                        drawText(String(trimmed.dropFirst(3)), font: .boldSystemFont(ofSize: 15.5), color: .label, spacingAfter: 8)
                    } else if trimmed.hasPrefix("# ") {
                        cursorY += 6
                        drawText(String(trimmed.dropFirst(2)), font: .boldSystemFont(ofSize: 18), color: .systemBlue, spacingAfter: 10)
                    } else if trimmed.hasPrefix("- ") || trimmed.hasPrefix("* ") || trimmed.hasPrefix("• ") {
                        drawText("•  " + String(trimmed.dropFirst(2)), font: .systemFont(ofSize: 11.5), color: .label, indent: 12, spacingAfter: 5)
                    } else {
                        drawText(trimmed, font: .systemFont(ofSize: 11.5), color: .label, spacingAfter: 8)
                    }
                }
            }

            for image in images {
                autoreleasepool {
                    let imgW = max(1, image.size.width * image.scale)
                    let imgH = max(1, image.size.height * image.scale)
                    let targetBounds: CGRect
                    let drawRect: CGRect
                    if pageSize == "fit" {
                        let longest = max(imgW, imgH)
                        let scale = 842.0 / longest
                        let w = max(72, (imgW * scale).rounded())
                        let h = max(72, (imgH * scale).rounded())
                        targetBounds = CGRect(x: 0, y: 0, width: w, height: h)
                        drawRect = targetBounds
                    } else {
                        targetBounds = imgW > imgH * 1.15 ? landscapeRect : pageRect
                        let inset = targetBounds.insetBy(dx: 24, dy: 24)
                        let scale = min(inset.width / imgW, inset.height / imgH)
                        let drawW = imgW * scale
                        let drawH = imgH * scale
                        drawRect = CGRect(
                            x: inset.minX + (inset.width - drawW) / 2,
                            y: inset.minY + (inset.height - drawH) / 2,
                            width: drawW,
                            height: drawH
                        )
                    }
                    ctx.beginPage(withBounds: targetBounds, pageInfo: [:])
                    pageNum += 1
                    ctx.cgContext.setFillColor(UIColor.white.cgColor)
                    ctx.cgContext.fill(targetBounds)
                    image.draw(in: drawRect)
                }
            }
        }
    }
}

// MARK: - On-Device Provider OAuth (GitHub Copilot, OpenAI ChatGPT, Google Gemini, Command Code)

struct LocalOAuthDevicePrompt: Sendable, Equatable {
    let kind: LocalProvider.AuthKind
    let verificationURL: URL
    let userCode: String
    let deviceCode: String
    let intervalSeconds: Double
}

struct LocalOAuthResult: Sendable, Equatable {
    let accessToken: String
    let refreshToken: String
    let expiresAt: Double
    let accountID: String
    let projectID: String
    let models: [String]
    let modelNames: [String: String]
    let modelReasoningEfforts: [String: [String]]

    init(
        accessToken: String,
        refreshToken: String,
        expiresAt: Double,
        accountID: String,
        projectID: String = "",
        models: [String],
        modelNames: [String: String] = [:],
        modelReasoningEfforts: [String: [String]] = [:]
    ) {
        self.accessToken = accessToken
        self.refreshToken = refreshToken
        self.expiresAt = expiresAt
        self.accountID = accountID
        self.projectID = projectID
        self.models = models
        self.modelNames = modelNames
        self.modelReasoningEfforts = modelReasoningEfforts
    }
}

enum LocalOAuthError: LocalizedError {
    case unsupported
    case requestFailed(String)
    case denied(String)
    case expired

    var errorDescription: String? {
        switch self {
        case .unsupported: return "该服务商暂不支持 OAuth 登录"
        case .requestFailed(let msg): return "OAuth 请求失败：\(msg)"
        case .denied(let msg): return "授权未通过：\(msg)"
        case .expired: return "授权码已过期，请重新获取"
        }
    }
}

enum LocalOAuthClient {
    private static let githubClientID = "Ov23li8tweQw6odWQebz"
    private static let openaiClientID = "app_EMoamEEZ73f0CkXaXp7hrann"
    private static let openaiIssuer = "https://auth.openai.com"

    static let commandCodeStudioAuthURL = URL(string: "https://commandcode.ai/studio/auth/cli")!
    static let commandCodeAPIBase = "https://api.commandcode.ai"
    static let commandCodeCLIVersion = "1.74.1"

    // MARK: Live Model Catalog (https://mtty.dev/models/api.json)

    static func fetchMttyModelCatalog(providerIDs: Set<String>) async -> [String: [LocalCatalogModel]]? {
        guard let url = URL(string: "https://mtty.dev/models/api.json") else { return nil }
        var req = URLRequest(url: url)
        req.httpMethod = "GET"
        req.setValue("miao/ios", forHTTPHeaderField: "User-Agent")
        req.setValue("application/json", forHTTPHeaderField: "Accept")
        req.timeoutInterval = 25
        guard let (data, response) = try? await URLSession.shared.data(for: req),
              let http = response as? HTTPURLResponse, (200..<300).contains(http.statusCode),
              let root = try? JSONSerialization.jsonObject(with: data) as? [String: Any] else {
            return nil
        }

        var result: [String: [LocalCatalogModel]] = [:]
        for pid in providerIDs {
            guard let providerObj = root[pid] as? [String: Any],
                  let modelsMap = providerObj["models"] as? [String: Any] else { continue }
            var entries: [LocalCatalogModel] = []
            for (modelID, rawValue) in modelsMap {
                guard let info = rawValue as? [String: Any] else { continue }
                if let status = info["status"] as? String, status == "deprecated" { continue }
                if modelID.hasSuffix("-healthcare") || modelID == "gpt-5-chat-latest" { continue }
                let name = (info["name"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
                let releaseDate = (info["release_date"] as? String) ?? ""
                entries.append(LocalCatalogModel(
                    id: modelID,
                    name: name.isEmpty ? LocalPresets.fallbackDisplayName(for: modelID) : name,
                    releaseDate: releaseDate
                ))
            }
            entries.sort { lhs, rhs in
                if lhs.releaseDate != rhs.releaseDate { return lhs.releaseDate > rhs.releaseDate }
                return lhs.id > rhs.id
            }
            if !entries.isEmpty {
                result[pid] = Array(entries.prefix(40))
            }
        }
        return result.isEmpty ? nil : result
    }

    // MARK: Device Flow (GitHub Copilot & OpenAI ChatGPT)

    static func startDeviceAuth(kind: LocalProvider.AuthKind) async throws -> LocalOAuthDevicePrompt {
        switch kind {
        case .githubCopilotOAuth:
            var req = URLRequest(url: URL(string: "https://github.com/login/device/code")!)
            req.httpMethod = "POST"
            req.setValue("application/json", forHTTPHeaderField: "Accept")
            req.setValue("application/json", forHTTPHeaderField: "Content-Type")
            req.setValue("miao/ios", forHTTPHeaderField: "User-Agent")
            req.timeoutInterval = 20
            req.httpBody = try JSONSerialization.data(withJSONObject: [
                "client_id": githubClientID,
                "scope": "read:user",
            ])
            let (data, response) = try await URLSession.shared.data(for: req)
            guard let http = response as? HTTPURLResponse, (200..<300).contains(http.statusCode),
                  let obj = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
                  let verificationStr = obj["verification_uri"] as? String,
                  let verificationURL = URL(string: verificationStr),
                  let userCode = obj["user_code"] as? String,
                  let deviceCode = obj["device_code"] as? String else {
                throw LocalOAuthError.requestFailed("无法从 GitHub 获取设备授权码，请检查网络")
            }
            let interval = (obj["interval"] as? Double) ?? Double((obj["interval"] as? Int) ?? 5)
            return LocalOAuthDevicePrompt(
                kind: .githubCopilotOAuth,
                verificationURL: verificationURL,
                userCode: userCode,
                deviceCode: deviceCode,
                intervalSeconds: max(5, interval)
            )

        case .openaiOAuth:
            var req = URLRequest(url: URL(string: "\(openaiIssuer)/api/accounts/deviceauth/usercode")!)
            req.httpMethod = "POST"
            req.setValue("application/json", forHTTPHeaderField: "Accept")
            req.setValue("application/json", forHTTPHeaderField: "Content-Type")
            req.setValue("miao/ios", forHTTPHeaderField: "User-Agent")
            req.timeoutInterval = 20
            req.httpBody = try JSONSerialization.data(withJSONObject: [
                "client_id": openaiClientID,
            ])
            let (data, response) = try await URLSession.shared.data(for: req)
            guard let http = response as? HTTPURLResponse, (200..<300).contains(http.statusCode),
                  let obj = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
                  let deviceAuthID = obj["device_auth_id"] as? String,
                  let userCode = obj["user_code"] as? String else {
                throw LocalOAuthError.requestFailed("无法从 OpenAI 获取设备授权码，请检查网络")
            }
            let rawInterval: Double
            if let s = obj["interval"] as? String, let parsed = Double(s) {
                rawInterval = parsed
            } else if let n = obj["interval"] as? Double {
                rawInterval = n
            } else if let i = obj["interval"] as? Int {
                rawInterval = Double(i)
            } else {
                rawInterval = 5
            }
            return LocalOAuthDevicePrompt(
                kind: .openaiOAuth,
                verificationURL: URL(string: "\(openaiIssuer)/codex/device")!,
                userCode: userCode,
                deviceCode: deviceAuthID,
                intervalSeconds: max(5, rawInterval)
            )

        case .apiKey, .commandCodeOAuth:
            throw LocalOAuthError.unsupported
        }
    }

    static func pollDeviceAuth(_ prompt: LocalOAuthDevicePrompt) async throws -> LocalOAuthResult {
        switch prompt.kind {
        case .githubCopilotOAuth:
            var interval = prompt.intervalSeconds
            let deadline = Date().addingTimeInterval(15 * 60)
            while Date() < deadline {
                try Task.checkCancellation()
                try await Task.sleep(for: .seconds(interval + 2))
                var req = URLRequest(url: URL(string: "https://github.com/login/oauth/access_token")!)
                req.httpMethod = "POST"
                req.setValue("application/json", forHTTPHeaderField: "Accept")
                req.setValue("application/json", forHTTPHeaderField: "Content-Type")
                req.setValue("miao/ios", forHTTPHeaderField: "User-Agent")
                req.timeoutInterval = 20
                req.httpBody = try JSONSerialization.data(withJSONObject: [
                    "client_id": githubClientID,
                    "device_code": prompt.deviceCode,
                    "grant_type": "urn:ietf:params:oauth:grant-type:device_code",
                ])
                let (data, response) = try await URLSession.shared.data(for: req)
                guard let http = response as? HTTPURLResponse, (200..<300).contains(http.statusCode),
                      let obj = try? JSONSerialization.jsonObject(with: data) as? [String: Any] else {
                    continue
                }
                if let access = obj["access_token"] as? String, !access.isEmpty {
                    let fetched = await fetchCopilotModels(token: access)
                    return LocalOAuthResult(
                        accessToken: access,
                        refreshToken: access,
                        expiresAt: 0,
                        accountID: "",
                        models: fetched.ids,
                        modelNames: fetched.names,
                        modelReasoningEfforts: fetched.efforts
                    )
                }
                let err = obj["error"] as? String ?? ""
                if err == "authorization_pending" { continue }
                if err == "slow_down" {
                    let next = (obj["interval"] as? Double) ?? Double((obj["interval"] as? Int) ?? 0)
                    interval = max(interval + 5, next)
                    continue
                }
                if err == "expired_token" { throw LocalOAuthError.expired }
                if !err.isEmpty { throw LocalOAuthError.denied(err) }
            }
            throw LocalOAuthError.expired

        case .openaiOAuth:
            let interval = prompt.intervalSeconds
            let deadline = Date().addingTimeInterval(15 * 60)
            while Date() < deadline {
                try Task.checkCancellation()
                try await Task.sleep(for: .seconds(interval + 2))
                var req = URLRequest(url: URL(string: "\(openaiIssuer)/api/accounts/deviceauth/token")!)
                req.httpMethod = "POST"
                req.setValue("application/json", forHTTPHeaderField: "Accept")
                req.setValue("application/json", forHTTPHeaderField: "Content-Type")
                req.setValue("miao/ios", forHTTPHeaderField: "User-Agent")
                req.timeoutInterval = 20
                req.httpBody = try JSONSerialization.data(withJSONObject: [
                    "device_auth_id": prompt.deviceCode,
                    "user_code": prompt.userCode,
                ])
                let (data, response) = try await URLSession.shared.data(for: req)
                guard let http = response as? HTTPURLResponse else { continue }
                if http.statusCode == 403 || http.statusCode == 404 {
                    continue
                }
                guard (200..<300).contains(http.statusCode),
                      let obj = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
                      let authCode = obj["authorization_code"] as? String,
                      let verifier = obj["code_verifier"] as? String else {
                    throw LocalOAuthError.denied("HTTP \(http.statusCode)")
                }
                return try await exchangeOpenAICode(code: authCode, verifier: verifier)
            }
            throw LocalOAuthError.expired

        case .apiKey, .commandCodeOAuth:
            throw LocalOAuthError.unsupported
        }
    }

    private static func exchangeOpenAICode(code: String, verifier: String) async throws -> LocalOAuthResult {
        var req = URLRequest(url: URL(string: "\(openaiIssuer)/oauth/token")!)
        req.httpMethod = "POST"
        req.setValue("application/x-www-form-urlencoded", forHTTPHeaderField: "Content-Type")
        req.setValue("miao/ios", forHTTPHeaderField: "User-Agent")
        req.timeoutInterval = 20
        req.httpBody = formEncoded([
            ("grant_type", "authorization_code"),
            ("code", code),
            ("redirect_uri", "\(openaiIssuer)/deviceauth/callback"),
            ("client_id", openaiClientID),
            ("code_verifier", verifier),
        ])
        let (data, response) = try await URLSession.shared.data(for: req)
        guard let http = response as? HTTPURLResponse, (200..<300).contains(http.statusCode),
              let obj = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
              let access = obj["access_token"] as? String, !access.isEmpty else {
            throw LocalOAuthError.requestFailed("交换 OpenAI Token 失败")
        }
        let refresh = obj["refresh_token"] as? String ?? ""
        let expiresIn = (obj["expires_in"] as? Double) ?? Double((obj["expires_in"] as? Int) ?? 3600)
        let idToken = obj["id_token"] as? String ?? ""
        let accountID = extractOpenAIAccountID(fromJWT: idToken) ?? extractOpenAIAccountID(fromJWT: access) ?? ""
        let live = await fetchOpenAICodexModels(accessToken: access, accountID: accountID)
        let fallback = LocalPresets.named("openai-oauth")?.models ?? ["gpt-6.3-astra", "gpt-6.2-sol", "gpt-5.4"]
        return LocalOAuthResult(
            accessToken: access,
            refreshToken: refresh,
            expiresAt: Date().timeIntervalSince1970 + expiresIn,
            accountID: accountID,
            models: live.ids.isEmpty ? fallback : live.ids,
            modelNames: live.names,
            modelReasoningEfforts: live.efforts
        )
    }

    static func refreshOpenAIToken(refreshToken: String, existingAccountID: String) async throws -> LocalOAuthResult {
        var req = URLRequest(url: URL(string: "\(openaiIssuer)/oauth/token")!)
        req.httpMethod = "POST"
        req.setValue("application/x-www-form-urlencoded", forHTTPHeaderField: "Content-Type")
        req.setValue("miao/ios", forHTTPHeaderField: "User-Agent")
        req.timeoutInterval = 45
        req.httpBody = formEncoded([
            ("grant_type", "refresh_token"),
            ("refresh_token", refreshToken),
            ("client_id", openaiClientID),
        ])
        // Use a dedicated ephemeral session so token refresh never collides with a stale
        // pooled socket on URLSession.shared and has enough budget for slow cross-region proxies.
        let cfg = URLSessionConfiguration.ephemeral
        cfg.timeoutIntervalForRequest = 45
        cfg.timeoutIntervalForResource = 60
        let session = URLSession(configuration: cfg)
        defer { session.finishTasksAndInvalidate() }

        let (data, response) = try await session.data(for: req)
        guard let http = response as? HTTPURLResponse else {
            throw LocalAgentError.badResponse
        }
        guard (200..<300).contains(http.statusCode) else {
            if http.statusCode == 400 || http.statusCode == 401 {
                throw LocalOAuthError.requestFailed("OpenAI 授权已失效，请在「本机配置」重新 OAuth 登录")
            }
            let detail = String(decoding: data.prefix(200), as: UTF8.self)
            throw LocalAgentError.provider(http.statusCode, detail.isEmpty ? "OpenAI 刷新授权暂时失败，请稍后重试" : detail)
        }
        guard let obj = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
              let access = obj["access_token"] as? String, !access.isEmpty else {
            throw LocalOAuthError.requestFailed("OpenAI 授权响应异常，请稍后重试")
        }
        let refresh = obj["refresh_token"] as? String ?? refreshToken
        let expiresIn = (obj["expires_in"] as? Double) ?? Double((obj["expires_in"] as? Int) ?? 3600)
        let idToken = obj["id_token"] as? String ?? ""
        let accountID = extractOpenAIAccountID(fromJWT: idToken)
            ?? extractOpenAIAccountID(fromJWT: access)
            ?? existingAccountID
        return LocalOAuthResult(
            accessToken: access,
            refreshToken: refresh,
            expiresAt: Date().timeIntervalSince1970 + expiresIn,
            accountID: accountID,
            models: []
        )
    }

    static func fetchOpenAICodexModels(accessToken: String, accountID: String) async -> (ids: [String], names: [String: String], efforts: [String: [String]]) {
        guard let url = URL(string: "https://chatgpt.com/backend-api/codex/models?client_version=0.100.0") else {
            return ([], [:], [:])
        }
        var req = URLRequest(url: url)
        req.httpMethod = "GET"
        req.setValue("Bearer \(accessToken)", forHTTPHeaderField: "Authorization")
        req.setValue("miao", forHTTPHeaderField: "originator")
        req.setValue("miao/ios", forHTTPHeaderField: "User-Agent")
        if !accountID.isEmpty {
            req.setValue(accountID, forHTTPHeaderField: "ChatGPT-Account-Id")
        }
        req.timeoutInterval = 15
        guard let (data, response) = try? await URLSession.shared.data(for: req),
              let http = response as? HTTPURLResponse, (200..<300).contains(http.statusCode),
              let obj = try? JSONSerialization.jsonObject(with: data) as? [String: Any] else {
            return ([], [:], [:])
        }
        let rawList = (obj["models"] as? [[String: Any]]) ?? (obj["data"] as? [[String: Any]]) ?? []
        var seen = Set<String>()
        var ids: [String] = []
        var names: [String: String] = [:]
        var efforts: [String: [String]] = [:]
        for item in rawList {
            if let visibility = item["visibility"] as? String, visibility == "hide" { continue }
            let rawID = (item["slug"] as? String) ?? (item["id"] as? String) ?? ""
            let id = rawID.trimmingCharacters(in: .whitespacesAndNewlines)
            guard !id.isEmpty else { continue }
            if seen.insert(id).inserted { ids.append(id) }
            if let display = ((item["display_name"] as? String) ?? (item["name"] as? String))?.trimmingCharacters(in: .whitespacesAndNewlines),
               !display.isEmpty {
                names[id] = display
            }
            if let rawLevels = item["supported_reasoning_levels"] as? [Any] {
                var parsed: [String] = []
                for entry in rawLevels {
                    let level: String?
                    if let s = entry as? String {
                        level = s
                    } else if let dict = entry as? [String: Any] {
                        level = (dict["effort"] as? String) ?? (dict["id"] as? String) ?? (dict["level"] as? String)
                    } else {
                        level = nil
                    }
                    if let cleaned = level?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased(),
                       !cleaned.isEmpty,
                       !parsed.contains(cleaned) {
                        parsed.append(cleaned)
                    }
                }
                efforts[id] = parsed
            }
        }
        return (ids, names, efforts)
    }

    static func fetchCopilotModels(token: String) async -> (ids: [String], names: [String: String], efforts: [String: [String]]) {
        var req = URLRequest(url: URL(string: "https://api.githubcopilot.com/models")!)
        req.httpMethod = "GET"
        req.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization")
        req.setValue("2026-06-01", forHTTPHeaderField: "X-GitHub-Api-Version")
        req.setValue("miao/ios", forHTTPHeaderField: "User-Agent")
        req.timeoutInterval = 15
        guard let (data, response) = try? await URLSession.shared.data(for: req),
              let http = response as? HTTPURLResponse, (200..<300).contains(http.statusCode),
              let obj = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
              let list = obj["data"] as? [[String: Any]] else {
            let fallback = LocalPresets.named("github-copilot")?.models ?? ["gpt-6.2-sol", "gpt-4.1"]
            return (fallback, [:], [:])
        }
        var seen = Set<String>()
        var picked: [String] = []
        var names: [String: String] = [:]
        var efforts: [String: [String]] = [:]
        for item in list {
            if let policy = item["policy"] as? [String: Any],
               (policy["state"] as? String)?.lowercased() == "disabled" {
                continue
            }
            guard item["model_picker_enabled"] as? Bool == true,
                  let id = item["id"] as? String, !id.isEmpty else { continue }
            if let endpoints = item["supported_endpoints"] as? [String],
               !endpoints.isEmpty,
               !endpoints.contains("/chat/completions") {
                continue
            }
            if seen.insert(id).inserted { picked.append(id) }
            if let display = (item["name"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines),
               !display.isEmpty {
                names[id] = display
            }
            let supports = (item["capabilities"] as? [String: Any])?["supports"] as? [String: Any]
            let rawEfforts = (supports?["reasoning_effort"] as? [Any])
                ?? (item["supported_reasoning_levels"] as? [Any])
            var parsed: [String] = []
            if let rawEfforts {
                for entry in rawEfforts {
                    let level: String?
                    if let s = entry as? String {
                        level = s
                    } else if let dict = entry as? [String: Any] {
                        level = (dict["effort"] as? String) ?? (dict["id"] as? String) ?? (dict["level"] as? String)
                    } else {
                        level = nil
                    }
                    if let cleaned = level?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased(),
                       !cleaned.isEmpty,
                       !parsed.contains(cleaned) {
                        parsed.append(cleaned)
                    }
                }
            }
            // Store explicitly even when empty so non-reasoning Copilot models (e.g. gpt-4.1)
            // hide the effort picker instead of falling back to fake levels.
            efforts[id] = parsed
        }
        let fallback = LocalPresets.named("github-copilot")?.models ?? ["gpt-6.2-sol", "gpt-4.1"]
        return (picked.isEmpty ? fallback : picked, names, efforts)
    }

    // MARK: Command Code Browser Auth

    static func completeCommandCodeLogin(apiKey rawKey: String) async throws -> LocalOAuthResult {
        let key = rawKey.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !key.isEmpty else {
            throw LocalOAuthError.requestFailed("请先粘贴 Command Code 授权密钥")
        }
        var whoamiReq = URLRequest(url: URL(string: "\(commandCodeAPIBase)/alpha/whoami")!)
        whoamiReq.httpMethod = "GET"
        whoamiReq.setValue("application/json", forHTTPHeaderField: "Accept")
        whoamiReq.setValue("Bearer \(key)", forHTTPHeaderField: "Authorization")
        whoamiReq.setValue(commandCodeCLIVersion, forHTTPHeaderField: "x-command-code-version")
        whoamiReq.timeoutInterval = 20
        let (data, response) = try await URLSession.shared.data(for: whoamiReq)
        guard let http = response as? HTTPURLResponse, (200..<300).contains(http.statusCode),
              let obj = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
              obj["success"] as? Bool == true else {
            throw LocalOAuthError.denied("Command Code 密钥验证失败，请确认已复制完整密钥")
        }
        let user = obj["user"] as? [String: Any]
        let accountID = (user?["email"] as? String) ?? (user?["userName"] as? String) ?? ""
        let fetched = await fetchCommandCodeModels(apiKey: key)
        return LocalOAuthResult(
            accessToken: key,
            refreshToken: key,
            expiresAt: 0,
            accountID: accountID,
            models: fetched.ids,
            modelNames: fetched.names,
            modelReasoningEfforts: fetched.efforts
        )
    }

    static func fetchCommandCodeModels(apiKey: String) async -> (ids: [String], names: [String: String], efforts: [String: [String]]) {
        guard let url = URL(string: "\(commandCodeAPIBase)/provider/v1/models") else { return ([], [:], [:]) }
        var req = URLRequest(url: url)
        req.httpMethod = "GET"
        req.setValue("application/json", forHTTPHeaderField: "Accept")
        req.setValue("Bearer \(apiKey)", forHTTPHeaderField: "Authorization")
        req.setValue(commandCodeCLIVersion, forHTTPHeaderField: "x-command-code-version")
        req.timeoutInterval = 15
        guard let (data, response) = try? await URLSession.shared.data(for: req),
              let http = response as? HTTPURLResponse, (200..<300).contains(http.statusCode),
              let obj = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
              let list = obj["data"] as? [[String: Any]] else {
            return ([], [:], [:])
        }
        var seen = Set<String>()
        var ids: [String] = []
        var names: [String: String] = [:]
        var efforts: [String: [String]] = [:]
        for item in list {
            guard let id = (item["id"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines),
                  !id.isEmpty else { continue }
            if seen.insert(id).inserted { ids.append(id) }
            if let display = (item["name"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines),
               !display.isEmpty {
                names[id] = display
            }
            let supports = (item["capabilities"] as? [String: Any])?["supports"] as? [String: Any]
            let rawEfforts = (item["supported_reasoning_levels"] as? [Any])
                ?? (supports?["reasoning_effort"] as? [Any])
                ?? (item["reasoning_efforts"] as? [Any])
            if let rawEfforts {
                var parsed: [String] = []
                for entry in rawEfforts {
                    let level: String?
                    if let s = entry as? String {
                        level = s
                    } else if let dict = entry as? [String: Any] {
                        level = (dict["effort"] as? String) ?? (dict["id"] as? String) ?? (dict["level"] as? String)
                    } else {
                        level = nil
                    }
                    if let cleaned = level?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased(),
                       !cleaned.isEmpty,
                       !parsed.contains(cleaned) {
                        parsed.append(cleaned)
                    }
                }
                efforts[id] = parsed
            }
        }
        return (ids, names, efforts)
    }

    // MARK: Helpers

    private static func formEncoded(_ pairs: [(String, String)]) -> Data {
        var allowed = CharacterSet.urlQueryAllowed
        allowed.remove(charactersIn: "&+=?")
        let str = pairs.map { k, v in
            let ek = k.addingPercentEncoding(withAllowedCharacters: allowed) ?? k
            let ev = v.addingPercentEncoding(withAllowedCharacters: allowed) ?? v
            return "\(ek)=\(ev)"
        }.joined(separator: "&")
        return Data(str.utf8)
    }

    private static func extractOpenAIAccountID(fromJWT jwt: String) -> String? {
        let parts = jwt.split(separator: ".")
        guard parts.count >= 2 else { return nil }
        var b64 = String(parts[1])
            .replacingOccurrences(of: "-", with: "+")
            .replacingOccurrences(of: "_", with: "/")
        let pad = (4 - b64.count % 4) % 4
        if pad > 0 { b64 += String(repeating: "=", count: pad) }
        guard let data = Data(base64Encoded: b64),
              let claims = try? JSONSerialization.jsonObject(with: data) as? [String: Any] else { return nil }
        if let direct = claims["chatgpt_account_id"] as? String, !direct.isEmpty { return direct }
        if let auth = claims["https://api.openai.com/auth"] as? [String: Any],
           let nested = auth["chatgpt_account_id"] as? String, !nested.isEmpty { return nested }
        if let orgs = claims["organizations"] as? [[String: Any]],
           let first = orgs.first?["id"] as? String, !first.isEmpty { return first }
        return nil
    }
}

// MARK: - Account Chat History Sync

struct LocalChatSyncMeta: Codable, Sendable, Equatable {
    var accountKey: String = ""
    var lastSyncedAt: Int64 = 0
    var deletedSessions: [String: Int64] = [:]
    var deletedGroups: [String: Int64] = [:]
    var groupUpdatedAt: [String: Int64] = [:]
    var dirtySessionIDs: Set<String> = []
    var dirtyGroupIDs: Set<String> = []
    var fileSyncVersion: Int = 0
    var pendingFileRefs: [String: String] = [:]

    init(
        accountKey: String = "",
        lastSyncedAt: Int64 = 0,
        deletedSessions: [String: Int64] = [:],
        deletedGroups: [String: Int64] = [:],
        groupUpdatedAt: [String: Int64] = [:],
        dirtySessionIDs: Set<String> = [],
        dirtyGroupIDs: Set<String> = [],
        fileSyncVersion: Int = 0,
        pendingFileRefs: [String: String] = [:]
    ) {
        self.accountKey = accountKey
        self.lastSyncedAt = lastSyncedAt
        self.deletedSessions = deletedSessions
        self.deletedGroups = deletedGroups
        self.groupUpdatedAt = groupUpdatedAt
        self.dirtySessionIDs = dirtySessionIDs
        self.dirtyGroupIDs = dirtyGroupIDs
        self.fileSyncVersion = fileSyncVersion
        self.pendingFileRefs = pendingFileRefs
    }

    init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        accountKey = try container.decodeIfPresent(String.self, forKey: .accountKey) ?? ""
        lastSyncedAt = try container.decodeIfPresent(Int64.self, forKey: .lastSyncedAt) ?? 0
        deletedSessions = try container.decodeIfPresent([String: Int64].self, forKey: .deletedSessions) ?? [:]
        deletedGroups = try container.decodeIfPresent([String: Int64].self, forKey: .deletedGroups) ?? [:]
        groupUpdatedAt = try container.decodeIfPresent([String: Int64].self, forKey: .groupUpdatedAt) ?? [:]
        dirtySessionIDs = try container.decodeIfPresent(Set<String>.self, forKey: .dirtySessionIDs) ?? []
        dirtyGroupIDs = try container.decodeIfPresent(Set<String>.self, forKey: .dirtyGroupIDs) ?? []
        fileSyncVersion = try container.decodeIfPresent(Int.self, forKey: .fileSyncVersion) ?? 0
        pendingFileRefs = try container.decodeIfPresent([String: String].self, forKey: .pendingFileRefs) ?? [:]
    }
}

enum LocalChatSyncEngine {
    static let maxSessionWireBytes = 1_200_000
    static let maxBatchSessions = 40
    static let maxBatchBytes = 3_000_000
    static let tombstoneRetentionMs: Int64 = 30 * 24 * 60 * 60 * 1000
    static let maxSyncFileBytes = 25 * 1024 * 1024
    static let maxInlineBlobBytes = 64 * 1024
    static let currentFileSyncVersion = 2

    static func normalizeSha256(_ raw: String) -> String? {
        let clean = raw.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        guard clean.count == 64 else { return nil }
        return clean.allSatisfy { ($0 >= "0" && $0 <= "9") || ($0 >= "a" && $0 <= "f") } ? clean : nil
    }

    static func sha256Hex(_ data: Data) -> String {
        SHA256.hash(data: data).map { String(format: "%02x", $0) }.joined()
    }

    static func referencedFiles(in session: LocalSession) -> [String] {
        var seen = Set<String>()
        var result: [String] = []
        for (idx, msg) in session.messages.enumerated() {
            let paths = (!msg.files.isEmpty || msg.role != .assistant)
                ? msg.files
                : extractLegacyToolFiles(messages: session.messages, assistantIndex: idx)
            for raw in paths {
                if let rel = normalizeSyncRelativePath(raw), seen.insert(rel).inserted {
                    result.append(rel)
                }
            }
        }
        return result
    }

    static let syncableToolNames: Set<String> = [
        "write_file",
        "create_pptx",
        "create_docx",
        "create_xlsx",
        "create_pdf",
        "merge_pdf",
        "split_pdf",
        "pdf_to_images",
        "rename_file",
        "create_zip",
        "generate_image",
        "render_image",
    ]

    static func normalizeSyncRelativePath(_ raw: String) -> String? {
        var cleaned = raw.trimmingCharacters(in: .whitespacesAndNewlines)
            .replacingOccurrences(of: "\\", with: "/")
        while cleaned.hasPrefix("./") { cleaned.removeFirst(2) }
        guard !cleaned.isEmpty, cleaned.count <= 240 else { return nil }
        guard !cleaned.hasPrefix("/"), !cleaned.contains("\0") else { return nil }
        let chars = Array(cleaned)
        if chars.count >= 2, chars[0].isLetter, chars[1] == ":" { return nil }
        let segments = cleaned.split(separator: "/", omittingEmptySubsequences: false)
        guard !segments.contains(where: { $0.isEmpty || $0 == "." || $0 == ".." }) else { return nil }
        return segments.joined(separator: "/")
    }

    static func extractLegacyToolFiles(messages: [LocalMessage], assistantIndex: Int) -> [String] {
        guard assistantIndex > 0, assistantIndex < messages.count else { return [] }
        var idx = assistantIndex - 1
        var legacyPaths: [String] = []
        while idx >= 0 {
            let prev = messages[idx]
            if prev.role == .user { break }
            if prev.role == .tool, syncableToolNames.contains(prev.toolName ?? "") {
                for prefix in ["已写入 ", "已生成 ", "已渲染 "] {
                    if prev.text.hasPrefix(prefix),
                       let endRange = prev.text.range(of: "（") ?? prev.text.range(of: "(") {
                        let startIdx = prev.text.index(prev.text.startIndex, offsetBy: prefix.count)
                        guard endRange.lowerBound > startIdx else { continue }
                        let name = String(prev.text[startIdx..<endRange.lowerBound])
                            .trimmingCharacters(in: .whitespacesAndNewlines)
                        if !name.isEmpty, !legacyPaths.contains(name) {
                            legacyPaths.insert(name, at: 0)
                        }
                    }
                }
            }
            idx -= 1
        }
        return legacyPaths
    }

    static func normalizeID(_ raw: String) -> String {
        raw.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
    }

    static func uuidForID(_ raw: String) -> UUID {
        let normalized = normalizeID(raw)
        if let parsed = UUID(uuidString: normalized) {
            return parsed
        }
        let digest = Array(SHA256.hash(data: Data(normalized.utf8)))
        var bytes = Array(digest.prefix(16))
        bytes[6] = (bytes[6] & 0x0F) | 0x50
        bytes[8] = (bytes[8] & 0x3F) | 0x80
        return UUID(uuid: (
            bytes[0], bytes[1], bytes[2], bytes[3],
            bytes[4], bytes[5], bytes[6], bytes[7],
            bytes[8], bytes[9], bytes[10], bytes[11],
            bytes[12], bytes[13], bytes[14], bytes[15]
        ))
    }

    static func dateToMs(_ date: Date) -> Int64 {
        max(1, Int64((date.timeIntervalSince1970 * 1000.0).rounded()))
    }

    static func msToDate(_ ms: Int64) -> Date {
        Date(timeIntervalSince1970: Double(ms) / 1000.0)
    }

    static func toWireGroup(_ group: LocalSessionGroup, updatedAt: Int64) -> HubChatGroupSync {
        let created = dateToMs(group.created)
        let updated = max(updatedAt, created)
        return HubChatGroupSync(
            id: normalizeID(group.id.uuidString),
            name: group.name,
            createdAt: created,
            updatedAt: updated,
            deletedAt: nil
        )
    }

    static func toWireSession(
        _ session: LocalSession,
        maxBytes: Int = maxSessionWireBytes,
        fileLoader: ((String) -> Data?)? = nil,
        fileRefResolver: ((String) -> String?)? = nil
    ) -> HubChatSessionSync {
        let updated = dateToMs(session.updated)
        let created = session.created.map(dateToMs) ?? updated
        let baseMessages: [HubChatMessageSync] = session.messages.enumerated().map { idx, msg in
            let resolvedFiles: [String]
            if !msg.files.isEmpty || msg.role != .assistant {
                resolvedFiles = msg.files
            } else {
                resolvedFiles = extractLegacyToolFiles(messages: session.messages, assistantIndex: idx)
            }
            var blobs: [String: String] = [:]
            if let fileLoader, !resolvedFiles.isEmpty {
                for rawPath in resolvedFiles {
                    guard let rel = normalizeSyncRelativePath(rawPath), blobs[rel] == nil else { continue }
                    guard let data = fileLoader(rel), !data.isEmpty, data.count <= maxInlineBlobBytes else { continue }
                    blobs[rel] = data.base64EncodedString()
                }
            }
            var refs: [String: String] = [:]
            if let fileRefResolver, !resolvedFiles.isEmpty {
                for rawPath in resolvedFiles {
                    guard let rel = normalizeSyncRelativePath(rawPath), refs[rel] == nil else { continue }
                    guard let rawSha = fileRefResolver(rel), let sha = normalizeSha256(rawSha) else { continue }
                    refs[rel] = sha
                }
            }
            return HubChatMessageSync(
                id: normalizeID(msg.id.uuidString),
                role: msg.role.rawValue,
                text: msg.text,
                toolName: msg.toolName,
                images: msg.images,
                files: resolvedFiles,
                fileBlobs: blobs,
                fileRefs: refs,
                attachmentContext: msg.attachmentContext,
                createdAtMs: msg.createdAt.map(dateToMs)
            )
        }
        func makeCandidate(_ msgs: [HubChatMessageSync]) -> HubChatSessionSync {
            HubChatSessionSync(
                id: normalizeID(session.id.uuidString),
                title: session.title,
                groupId: session.groupID.map { normalizeID($0.uuidString) },
                createdAt: created,
                updatedAt: updated,
                lastInputAt: session.lastInputAt.map(dateToMs),
                archivedAt: session.archivedAt.map(dateToMs),
                deletedAt: nil,
                messages: msgs
            )
        }
        let encoder = JSONEncoder()
        let full = makeCandidate(baseMessages)
        if let data = try? encoder.encode(full), data.count <= maxBytes {
            return full
        }
        let compactBlobs = makeCandidate(baseMessages.map {
            HubChatMessageSync(
                id: $0.id, role: $0.role, text: $0.text, toolName: $0.toolName,
                images: $0.images, files: $0.files,
                fileBlobs: $0.fileBlobs.filter { $0.value.count <= 175_000 },
                fileRefs: $0.fileRefs,
                attachmentContext: $0.attachmentContext,
                createdAtMs: $0.createdAtMs
            )
        })
        if let data = try? encoder.encode(compactBlobs), data.count <= maxBytes {
            return compactBlobs
        }
        let withoutBlobs = makeCandidate(baseMessages.map {
            HubChatMessageSync(
                id: $0.id, role: $0.role, text: $0.text, toolName: $0.toolName,
                images: $0.images, files: $0.files, fileBlobs: [:], fileRefs: $0.fileRefs,
                attachmentContext: $0.attachmentContext,
                createdAtMs: $0.createdAtMs
            )
        })
        if let data = try? encoder.encode(withoutBlobs), data.count <= maxBytes {
            return withoutBlobs
        }
        return makeCandidate(baseMessages.map {
            HubChatMessageSync(
                id: $0.id, role: $0.role, text: $0.text, toolName: $0.toolName,
                images: [], files: $0.files, fileBlobs: [:], fileRefs: $0.fileRefs,
                attachmentContext: $0.attachmentContext,
                createdAtMs: $0.createdAtMs
            )
        })
    }

    struct MergeResult {
        let groups: [LocalSessionGroup]
        let sessions: [LocalSession]
        let meta: LocalChatSyncMeta
        let changed: Bool
        let materializedFiles: Bool
        let pendingFileRefs: [String: String]
    }

    static func merge(
        localGroups: [LocalSessionGroup],
        localSessions: [LocalSession],
        meta: LocalChatSyncMeta,
        remote: HubChatSyncResult,
        activeStreamingIDs: Set<UUID> = [],
        fileWriter: ((String, Data) -> Bool)? = nil
    ) -> MergeResult {
        let streamingKeys = Set(activeStreamingIDs.map { normalizeID($0.uuidString) })
        var changed = false
        var materializedAny = false
        var pendingFileRefs: [String: String] = [:]

        var groupsByKey: [String: LocalSessionGroup] = [:]
        var groupOrder: [String] = []
        for group in localGroups {
            let key = normalizeID(group.id.uuidString)
            if groupsByKey[key] == nil { groupOrder.append(key) }
            groupsByKey[key] = group
        }
        var deletedGroups = meta.deletedGroups
        var groupUpdatedAt = meta.groupUpdatedAt
        var dirtyGroups = meta.dirtyGroupIDs

        for rg in remote.groups {
            let key = normalizeID(rg.id)
            guard !key.isEmpty else { continue }
            let existing = groupsByKey[key]
            let localDeletedAt = deletedGroups[key] ?? 0
            let localUpdated = groupUpdatedAt[key] ?? existing.map { dateToMs($0.created) } ?? 0

            if let remoteDeleted = rg.deletedAt, remoteDeleted > 0 {
                if rg.updatedAt >= localUpdated && rg.updatedAt >= localDeletedAt {
                    if existing != nil {
                        groupsByKey.removeValue(forKey: key)
                        groupOrder.removeAll { $0 == key }
                        changed = true
                    }
                    deletedGroups[key] = max(remoteDeleted, rg.updatedAt)
                    groupUpdatedAt.removeValue(forKey: key)
                    dirtyGroups.remove(key)
                }
            } else {
                if localDeletedAt > rg.updatedAt { continue }
                let resolvedName = rg.name.trimmingCharacters(in: .whitespacesAndNewlines)
                if let existing {
                    if rg.updatedAt > localUpdated || (rg.updatedAt == localUpdated && !resolvedName.isEmpty && resolvedName != existing.name) {
                        var updatedGroup = existing
                        if !resolvedName.isEmpty && resolvedName != existing.name {
                            updatedGroup.name = resolvedName
                            changed = true
                        }
                        groupsByKey[key] = updatedGroup
                        groupUpdatedAt[key] = max(1, rg.updatedAt)
                        deletedGroups.removeValue(forKey: key)
                        dirtyGroups.remove(key)
                    } else if rg.updatedAt == localUpdated {
                        dirtyGroups.remove(key)
                    }
                } else {
                    let createdGroup = LocalSessionGroup(
                        id: uuidForID(key),
                        name: resolvedName.isEmpty ? "未命名分组" : resolvedName,
                        created: msToDate(rg.createdAt > 0 ? rg.createdAt : rg.updatedAt)
                    )
                    groupsByKey[key] = createdGroup
                    groupOrder.append(key)
                    groupUpdatedAt[key] = max(1, rg.updatedAt)
                    deletedGroups.removeValue(forKey: key)
                    dirtyGroups.remove(key)
                    changed = true
                }
            }
        }

        let validGroupKeys = Set(groupsByKey.keys)

        var sessionsByKey: [String: LocalSession] = [:]
        var localLatestUpdatedByFile: [String: Int64] = [:]
        for session in localSessions {
            sessionsByKey[normalizeID(session.id.uuidString)] = session
            let sessionMs = dateToMs(session.updated)
            for rel in referencedFiles(in: session) {
                if sessionMs > (localLatestUpdatedByFile[rel] ?? 0) {
                    localLatestUpdatedByFile[rel] = sessionMs
                }
            }
        }
        var pendingFileRefUpdatedAt: [String: Int64] = [:]
        var materializedBlobUpdatedAt: [String: Int64] = [:]
        var deletedSessions = meta.deletedSessions
        var dirtySessions = meta.dirtySessionIDs

        for rs in remote.sessions {
            let key = normalizeID(rs.id)
            guard !key.isEmpty, !streamingKeys.contains(key) else { continue }
            let existing = sessionsByKey[key]
            let localDeletedAt = deletedSessions[key] ?? 0
            let localUpdated = existing.map { dateToMs($0.updated) } ?? 0

            if let remoteDeleted = rs.deletedAt, remoteDeleted > 0 {
                if rs.updatedAt >= localUpdated && rs.updatedAt >= localDeletedAt {
                    if existing != nil {
                        sessionsByKey.removeValue(forKey: key)
                        changed = true
                    }
                    deletedSessions[key] = max(remoteDeleted, rs.updatedAt)
                    dirtySessions.remove(key)
                }
            } else {
                if localDeletedAt > rs.updatedAt { continue }
                guard !rs.messages.isEmpty else { continue }
                for msg in rs.messages {
                    if let fileWriter {
                        for (rawPath, b64) in msg.fileBlobs {
                            guard let rel = normalizeSyncRelativePath(rawPath) else { continue }
                            let localNewest = localLatestUpdatedByFile[rel] ?? 0
                            let prevBlobUpdated = materializedBlobUpdatedAt[rel] ?? 0
                            guard rs.updatedAt >= localNewest, rs.updatedAt >= prevBlobUpdated else { continue }
                            guard let data = Data(base64Encoded: b64, options: .ignoreUnknownCharacters),
                                  !data.isEmpty, data.count <= maxSyncFileBytes else { continue }
                            materializedBlobUpdatedAt[rel] = rs.updatedAt
                            if fileWriter(rel, data) {
                                materializedAny = true
                            }
                        }
                    }
                    for (rawPath, rawSha) in msg.fileRefs {
                        guard let rel = normalizeSyncRelativePath(rawPath),
                              let sha = normalizeSha256(rawSha) else { continue }
                        let localNewest = localLatestUpdatedByFile[rel] ?? 0
                        let prevRefUpdated = pendingFileRefUpdatedAt[rel] ?? 0
                        if rs.updatedAt >= localNewest && rs.updatedAt >= prevRefUpdated {
                            pendingFileRefs[rel] = sha
                            pendingFileRefUpdatedAt[rel] = rs.updatedAt
                        }
                    }
                }
                let remoteWins = existing == nil
                    || rs.updatedAt > localUpdated
                    || (rs.updatedAt == localUpdated && rs.messages.count > (existing?.messages.count ?? 0))
                    || (rs.updatedAt == localUpdated && rs.archivedAt != existing?.archivedAt.map(dateToMs))
                if remoteWins {
                    let resolvedGroupUUID: UUID?
                    if let gid = rs.groupId.map(normalizeID), validGroupKeys.contains(gid) {
                        resolvedGroupUUID = groupsByKey[gid]?.id ?? uuidForID(gid)
                    } else {
                        resolvedGroupUUID = nil
                    }
                    let localMessages: [LocalMessage] = rs.messages.compactMap { msg in
                        guard let role = LocalMessage.Role(rawValue: msg.role) else { return nil }
                        return LocalMessage(
                            id: uuidForID(msg.id),
                            role: role,
                            text: msg.text,
                            toolName: msg.toolName,
                            images: msg.images,
                            files: msg.files,
                            modelImages: [],
                            attachmentContext: msg.attachmentContext,
                            createdAt: msg.createdAtMs.map(msToDate)
                        )
                    }
                    guard !localMessages.isEmpty else { continue }
                    let targetUUID = existing?.id ?? uuidForID(key)
                    let trimmedTitle = rs.title.trimmingCharacters(in: .whitespacesAndNewlines)
                    let resolvedTitle = trimmedTitle.isEmpty
                        ? String(localMessages.first(where: { $0.role == .user })?.text.prefix(30) ?? "")
                        : trimmedTitle
                    sessionsByKey[key] = LocalSession(
                        id: targetUUID,
                        title: resolvedTitle,
                        groupID: resolvedGroupUUID,
                        messages: localMessages,
                        updated: msToDate(rs.updatedAt),
                        created: msToDate(rs.createdAt > 0 ? rs.createdAt : rs.updatedAt),
                        lastInputAt: rs.lastInputAt.map(msToDate) ?? msToDate(rs.updatedAt),
                        archivedAt: rs.archivedAt.map(msToDate)
                    )
                    deletedSessions.removeValue(forKey: key)
                    dirtySessions.remove(key)
                    changed = true
                } else if let existing {
                    var remoteById: [String: HubChatMessageSync] = [:]
                    for rm in rs.messages { remoteById[normalizeID(rm.id)] = rm }
                    var backfilled = false
                    let patched: [LocalMessage] = existing.messages.map { lm in
                        guard let rm = remoteById[normalizeID(lm.id.uuidString)] else { return lm }
                        var next = lm
                        if next.files.isEmpty && !rm.files.isEmpty {
                            next.files = rm.files
                            backfilled = true
                        }
                        if next.images.isEmpty && !rm.images.isEmpty {
                            next.images = rm.images
                            backfilled = true
                        }
                        return next
                    }
                    if backfilled {
                        var copy = existing
                        copy.messages = patched
                        sessionsByKey[key] = copy
                        changed = true
                    }
                    if rs.updatedAt == localUpdated && rs.messages.count == existing.messages.count {
                        dirtySessions.remove(key)
                    }
                }
            }
        }

        let cleanedSessions: [LocalSession] = sessionsByKey.values.map { session in
            guard let gid = session.groupID else { return session }
            if !validGroupKeys.contains(normalizeID(gid.uuidString)) {
                changed = true
                var copy = session
                copy.groupID = nil
                return copy
            }
            return session
        }.sorted { $0.updated > $1.updated }

        let orderedGroups = groupOrder.compactMap { groupsByKey[$0] }
        let cutoff = remote.serverTime - tombstoneRetentionMs
        let nextMeta = LocalChatSyncMeta(
            accountKey: meta.accountKey,
            lastSyncedAt: max(meta.lastSyncedAt, remote.serverTime),
            deletedSessions: deletedSessions.filter { $0.value >= cutoff },
            deletedGroups: deletedGroups.filter { $0.value >= cutoff },
            groupUpdatedAt: groupUpdatedAt.filter { validGroupKeys.contains($0.key) },
            dirtySessionIDs: dirtySessions,
            dirtyGroupIDs: dirtyGroups,
            fileSyncVersion: meta.fileSyncVersion,
            pendingFileRefs: meta.pendingFileRefs
        )

        return MergeResult(
            groups: orderedGroups,
            sessions: cleanedSessions,
            meta: nextMeta,
            changed: changed,
            materializedFiles: materializedAny,
            pendingFileRefs: pendingFileRefs
        )
    }
}

extension LocalAgent {
    func bindAccountSync(
        accountKeyProvider: (@MainActor () async -> String?)?,
        transport: (@MainActor (Int64, [HubChatGroupSync], [HubChatSessionSync]) async throws -> HubChatSyncResult?)?,
        fileTransport: ChatFileSyncTransport? = nil
    ) {
        syncAccountKeyProvider = accountKeyProvider
        syncTransport = transport
        syncFileTransport = fileTransport
        if accountKeyProvider == nil || transport == nil {
            syncDebounceTask?.cancel()
            syncDebounceTask = nil
            chatSyncError = nil
        }
    }

    func scheduleChatSync(delayMs: Int = 1500) {
        guard syncAccountKeyProvider != nil, syncTransport != nil else { return }
        syncDebounceTask?.cancel()
        syncDebounceTask = Task { [weak self] in
            if delayMs > 0 {
                try? await Task.sleep(for: .milliseconds(delayMs))
            }
            guard !Task.isCancelled, let self else { return }
            await self.syncAccountChats(forceFull: false)
        }
    }

    func syncAccountChats(forceFull: Bool = false) async {
        guard !chatSyncBusy,
              !historyLoadBlocked, !groupsLoadBlocked,
              let keyProvider = syncAccountKeyProvider,
              let transport = syncTransport else { return }
        chatSyncBusy = true
        chatSyncError = nil
        defer { chatSyncBusy = false }

        do {
            guard let accountKey = await keyProvider(), !accountKey.isEmpty else { return }
            let switchedAccount = !syncMeta.accountKey.isEmpty && syncMeta.accountKey != accountKey
            let needsFileSyncMigration = syncMeta.fileSyncVersion < LocalChatSyncEngine.currentFileSyncVersion
            let initialForAccount = forceFull || needsFileSyncMigration || syncMeta.accountKey != accountKey || syncMeta.lastSyncedAt <= 0
            if switchedAccount {
                syncMeta.accountKey = accountKey
                syncMeta.lastSyncedAt = 0
            } else if syncMeta.accountKey.isEmpty {
                syncMeta.accountKey = accountKey
            }

            var groupsToPush: [HubChatGroupSync] = []
            var existingGroupKeys: Set<String> = []
            for group in groups {
                let key = LocalChatSyncEngine.normalizeID(group.id.uuidString)
                existingGroupKeys.insert(key)
                if initialForAccount || syncMeta.dirtyGroupIDs.contains(key) {
                    let updated = syncMeta.groupUpdatedAt[key] ?? LocalChatSyncEngine.dateToMs(group.created)
                    groupsToPush.append(LocalChatSyncEngine.toWireGroup(group, updatedAt: updated))
                }
            }
            for (key, deletedAt) in syncMeta.deletedGroups where !existingGroupKeys.contains(key) {
                if initialForAccount || syncMeta.dirtyGroupIDs.contains(key) {
                    groupsToPush.append(HubChatGroupSync(
                        id: key,
                        name: "",
                        createdAt: deletedAt,
                        updatedAt: deletedAt,
                        deletedAt: deletedAt
                    ))
                }
            }

            var sessionsEligibleToPush: [LocalSession] = []
            var existingSessionKeys: Set<String> = []
            for session in sessions where !session.messages.isEmpty {
                let key = LocalChatSyncEngine.normalizeID(session.id.uuidString)
                existingSessionKeys.insert(key)
                if runningSessionIDs.contains(session.id) { continue }
                if initialForAccount || syncMeta.dirtySessionIDs.contains(key) {
                    sessionsEligibleToPush.append(session)
                }
            }
            let (uploadedFileRefs, failedUploadPaths) = await uploadMissingWorkspaceFiles(for: sessionsEligibleToPush)

            var sessionsToPush: [HubChatSessionSync] = []
            for session in sessionsEligibleToPush {
                sessionsToPush.append(
                    LocalChatSyncEngine.toWireSession(
                        session,
                        fileLoader: { [weak self] rel in self?.loadInlineSyncWorkspaceFile(rel) },
                        fileRefResolver: { rel in uploadedFileRefs[rel] }
                    )
                )
            }
            for (key, deletedAt) in syncMeta.deletedSessions where !existingSessionKeys.contains(key) {
                if initialForAccount || syncMeta.dirtySessionIDs.contains(key) {
                    sessionsToPush.append(HubChatSessionSync(
                        id: key,
                        title: "",
                        groupId: nil,
                        createdAt: deletedAt,
                        updatedAt: deletedAt,
                        deletedAt: deletedAt,
                        messages: []
                    ))
                }
            }

            let since: Int64 = initialForAccount ? 0 : max(0, syncMeta.lastSyncedAt - 2000)
            let batches = Self.buildSyncBatches(sessionsToPush)
            var mergedAny = false
            var allPendingFileRefs: [String: String] = syncMeta.pendingFileRefs
            for (index, batch) in batches.enumerated() {
                let isFirst = index == 0
                let isLast = index == batches.count - 1
                guard let response = try await transport(
                    isLast ? since : (Int64.max / 2),
                    isFirst ? groupsToPush : [],
                    batch
                ) else { return }

                var metaWithAccount = syncMeta
                metaWithAccount.accountKey = accountKey
                let merged = LocalChatSyncEngine.merge(
                    localGroups: groups,
                    localSessions: sessions,
                    meta: metaWithAccount,
                    remote: response,
                    activeStreamingIDs: runningSessionIDs,
                    fileWriter: { [weak self] rel, data in
                        self?.materializeSyncWorkspaceFile(rel: rel, data: data) ?? false
                    }
                )
                syncMeta = merged.meta
                if merged.materializedFiles {
                    workspaceFileRevision &+= 1
                }
                for (rel, sha) in merged.pendingFileRefs {
                    allPendingFileRefs[rel] = sha
                }
                if merged.changed {
                    mergedAny = true
                    groups = merged.groups
                    sessions = merged.sessions
                    if let activeID = currentID, !sessions.contains(where: { $0.id == activeID }) {
                        currentID = nil
                        draftGroupID = nil
                    }
                }
            }

            if mergedAny {
                persistGroups()
                persist()
            }
            var remainingPendingFileRefs = allPendingFileRefs
            if !allPendingFileRefs.isEmpty {
                let (downloadedAny, unfulfilled) = await downloadMissingWorkspaceFiles(allPendingFileRefs)
                remainingPendingFileRefs = unfulfilled
                if downloadedAny {
                    workspaceFileRevision &+= 1
                }
            }
            let failedSessionKeys = Set(
                sessionsEligibleToPush.compactMap { session -> String? in
                    let hasFailed = LocalChatSyncEngine.referencedFiles(in: session).contains { failedUploadPaths.contains($0) }
                    return hasFailed ? LocalChatSyncEngine.normalizeID(session.id.uuidString) : nil
                }
            )
            let uploadedGroups = Set(groupsToPush.map(\.id))
            let uploadedSessions = Set(sessionsToPush.map(\.id)).subtracting(failedSessionKeys)
            syncMeta.dirtyGroupIDs.subtract(uploadedGroups)
            syncMeta.dirtySessionIDs.subtract(uploadedSessions)
            syncMeta.dirtySessionIDs.formUnion(failedSessionKeys)
            syncMeta.fileSyncVersion = LocalChatSyncEngine.currentFileSyncVersion
            syncMeta.pendingFileRefs = remainingPendingFileRefs
            saveSyncMeta()
            chatSyncLastAt = Date()
        } catch is CancellationError {
            return
        } catch {
            chatSyncError = "对话同步暂时不可用，已保存在本机"
        }
    }

    private func loadInlineSyncWorkspaceFile(_ rel: String) -> Data? {
        guard let safe = LocalChatSyncEngine.normalizeSyncRelativePath(rel),
              let url = try? resolve(safe) else { return nil }
        guard let attrs = try? FileManager.default.attributesOfItem(atPath: url.path),
              let size = attrs[.size] as? Int,
              size > 0, size <= LocalChatSyncEngine.maxInlineBlobBytes else { return nil }
        return try? Data(contentsOf: url)
    }

    private func uploadMissingWorkspaceFiles(for sessionsToPush: [LocalSession]) async -> (refs: [String: String], failedPaths: Set<String>) {
        guard let fileTransport = syncFileTransport else { return ([:], []) }
        var resolvedItems: [(rel: String, url: URL, mime: String)] = []
        var seen = Set<String>()
        for session in sessionsToPush {
            for rel in LocalChatSyncEngine.referencedFiles(in: session) where seen.insert(rel).inserted {
                if let url = try? resolve(rel) {
                    resolvedItems.append((rel: rel, url: url, mime: Self.inferLocalMimeType(for: url.pathExtension)))
                }
            }
        }
        guard !resolvedItems.isEmpty else { return ([:], []) }

        struct Candidate: Sendable { let rel: String; let url: URL; let sha256: String; let mime: String }
        let maxBytes = LocalChatSyncEngine.maxSyncFileBytes
        let candidates: [Candidate] = await Task.detached(priority: .utility) {
            var out: [Candidate] = []
            for item in resolvedItems {
                guard let attrs = try? FileManager.default.attributesOfItem(atPath: item.url.path),
                      let size = attrs[.size] as? Int,
                      size > 0, size <= maxBytes,
                      let data = try? Data(contentsOf: item.url) else { continue }
                let sha = LocalChatSyncEngine.sha256Hex(data)
                out.append(Candidate(rel: item.rel, url: item.url, sha256: sha, mime: item.mime))
            }
            return out
        }.value
        guard !candidates.isEmpty else { return ([:], []) }

        let uniqueHashes = Array(Set(candidates.map(\.sha256)))
        var uploadedHashes = (try? await fileTransport.existingFiles(uniqueHashes)) ?? []
        for item in candidates where !uploadedHashes.contains(item.sha256) {
            let itemURL = item.url
            guard let data = await Task.detached(priority: .utility, operation: { try? Data(contentsOf: itemURL) }).value else { continue }
            let ok = (try? await fileTransport.uploadFile(item.sha256, item.url.lastPathComponent, item.mime, data)) ?? false
            if ok { uploadedHashes.insert(item.sha256) }
        }
        var refs: [String: String] = [:]
        var failedPaths = Set<String>()
        for item in candidates {
            if uploadedHashes.contains(item.sha256) {
                refs[item.rel] = item.sha256
            } else {
                failedPaths.insert(item.rel)
            }
        }
        return (refs, failedPaths)
    }

    private func downloadMissingWorkspaceFiles(_ refs: [String: String]) async -> (anyWritten: Bool, unfulfilled: [String: String]) {
        guard let fileTransport = syncFileTransport else { return (false, refs) }
        var resolvedTargets: [(rel: String, url: URL, expectedSha: String)] = []
        for (rel, expectedSha) in refs {
            if let url = try? resolve(rel) {
                resolvedTargets.append((rel: rel, url: url, expectedSha: expectedSha))
            }
        }
        let missing: [(rel: String, url: URL, expectedSha: String)] = await Task.detached(priority: .utility) {
            resolvedTargets.filter { item in
                guard let existing = try? Data(contentsOf: item.url), !existing.isEmpty else { return true }
                return LocalChatSyncEngine.sha256Hex(existing) != item.expectedSha
            }
        }.value
        guard !missing.isEmpty else { return (false, [:]) }

        var anyWritten = false
        var remaining: [String: String] = [:]
        let maxBytes = LocalChatSyncEngine.maxSyncFileBytes
        let writeOpts = Self.writeOptions
        for item in missing {
            guard let data = try? await fileTransport.downloadFile(item.expectedSha),
                  !data.isEmpty, data.count <= maxBytes else {
                remaining[item.rel] = item.expectedSha
                continue
            }
            let targetURL = item.url
            let expectedSha = item.expectedSha
            let writeOutcome: (verified: Bool, written: Bool) = await Task.detached(priority: .utility) {
                guard LocalChatSyncEngine.sha256Hex(data) == expectedSha else { return (false, false) }
                if let existing = try? Data(contentsOf: targetURL), existing == data {
                    return (true, false)
                }
                do {
                    try FileManager.default.createDirectory(at: targetURL.deletingLastPathComponent(), withIntermediateDirectories: true)
                    try data.write(to: targetURL, options: writeOpts)
                    return (true, true)
                } catch {
                    return (false, false)
                }
            }.value
            if writeOutcome.written { anyWritten = true }
            if !writeOutcome.verified { remaining[item.rel] = item.expectedSha }
        }
        return (anyWritten, remaining)
    }

    private func materializeSyncWorkspaceFile(rel: String, data: Data) -> Bool {
        guard let safe = LocalChatSyncEngine.normalizeSyncRelativePath(rel),
              !data.isEmpty, data.count <= LocalChatSyncEngine.maxSyncFileBytes,
              let url = try? resolve(safe) else { return false }
        if let existing = try? Data(contentsOf: url), existing == data {
            return false
        }
        do {
            try FileManager.default.createDirectory(at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
            try data.write(to: url, options: Self.writeOptions)
            return true
        } catch {
            return false
        }
    }

    private static func buildSyncBatches(_ items: [HubChatSessionSync]) -> [[HubChatSessionSync]] {
        guard !items.isEmpty else { return [[]] }
        var batches: [[HubChatSessionSync]] = []
        var current: [HubChatSessionSync] = []
        var currentBytes = 0
        let encoder = JSONEncoder()
        for item in items {
            let size = (try? encoder.encode(item).count) ?? 0
            if !current.isEmpty && (current.count >= LocalChatSyncEngine.maxBatchSessions || currentBytes + size > LocalChatSyncEngine.maxBatchBytes) {
                batches.append(current)
                current = []
                currentBytes = 0
            }
            current.append(item)
            currentBytes += size
        }
        if !current.isEmpty { batches.append(current) }
        return batches
    }

    fileprivate func markSessionDirty(_ id: UUID) {
        let key = LocalChatSyncEngine.normalizeID(id.uuidString)
        syncMeta.deletedSessions.removeValue(forKey: key)
        syncMeta.dirtySessionIDs.insert(key)
        saveSyncMeta()
    }

    fileprivate func markSessionDeleted(_ id: UUID, at date: Date = Date()) {
        let key = LocalChatSyncEngine.normalizeID(id.uuidString)
        syncMeta.deletedSessions[key] = LocalChatSyncEngine.dateToMs(date)
        syncMeta.dirtySessionIDs.insert(key)
        saveSyncMeta()
    }

    fileprivate func markGroupDirty(_ id: UUID, at date: Date = Date()) {
        let key = LocalChatSyncEngine.normalizeID(id.uuidString)
        syncMeta.deletedGroups.removeValue(forKey: key)
        syncMeta.groupUpdatedAt[key] = LocalChatSyncEngine.dateToMs(date)
        syncMeta.dirtyGroupIDs.insert(key)
        saveSyncMeta()
    }

    fileprivate func markGroupDeleted(_ id: UUID, at date: Date = Date()) {
        let key = LocalChatSyncEngine.normalizeID(id.uuidString)
        syncMeta.deletedGroups[key] = LocalChatSyncEngine.dateToMs(date)
        syncMeta.groupUpdatedAt.removeValue(forKey: key)
        syncMeta.dirtyGroupIDs.insert(key)
        saveSyncMeta()
    }

    private func saveSyncMeta() {
        guard !historyLoadBlocked, !groupsLoadBlocked else { return }
        guard let data = try? JSONEncoder().encode(syncMeta) else { return }
        try? FileManager.default.createDirectory(at: syncMetaURL.deletingLastPathComponent(),
                                                 withIntermediateDirectories: true)
        try? data.write(to: syncMetaURL, options: Self.writeOptions)
    }
}


@MainActor
private final class OffscreenWebImageRenderer: NSObject, WKNavigationDelegate {
    private let webView: WKWebView
    private var continuation: CheckedContinuation<Void, Error>?
    private var timeoutTask: Task<Void, Never>?

    private init(width: Int, height: Int, opaque: Bool) {
        let config = WKWebViewConfiguration()
        config.defaultWebpagePreferences.allowsContentJavaScript = false
        webView = WKWebView(frame: CGRect(x: 0, y: 0, width: width, height: height), configuration: config)
        webView.isOpaque = opaque
        webView.backgroundColor = opaque ? .white : .clear
        webView.scrollView.backgroundColor = opaque ? .white : .clear
        super.init()
        webView.navigationDelegate = self
    }

    static func render(html: String, width: Int, height: Int, opaque: Bool) async throws -> UIImage {
        let renderer = OffscreenWebImageRenderer(width: width, height: height, opaque: opaque)
        defer { renderer.cleanup() }
        try await renderer.load(html: html)
        try Task.checkCancellation()
        try? await Task.sleep(for: .milliseconds(180))
        try Task.checkCancellation()
        let snapConfig = WKSnapshotConfiguration()
        snapConfig.rect = CGRect(x: 0, y: 0, width: width, height: height)
        snapConfig.snapshotWidth = NSNumber(value: width)
        return try await renderer.webView.takeSnapshot(configuration: snapConfig)
    }

    private func finish(with result: Result<Void, Error>) {
        timeoutTask?.cancel()
        timeoutTask = nil
        guard let cont = continuation else { return }
        continuation = nil
        webView.stopLoading()
        switch result {
        case .success:
            cont.resume()
        case .failure(let error):
            cont.resume(throwing: error)
        }
    }

    private func cleanup() {
        timeoutTask?.cancel()
        timeoutTask = nil
        webView.stopLoading()
        webView.navigationDelegate = nil
    }

    private func load(html: String) async throws {
        try await withTaskCancellationHandler {
            try await withCheckedThrowingContinuation { (cont: CheckedContinuation<Void, Error>) in
                if Task.isCancelled {
                    cont.resume(throwing: CancellationError())
                    return
                }
                self.continuation = cont
                self.timeoutTask = Task { @MainActor [weak self] in
                    try? await Task.sleep(for: .seconds(15))
                    self?.finish(with: .failure(LocalAgentError.toolFailed("图片渲染超时")))
                }
                self.webView.loadHTMLString(html, baseURL: nil)
            }
        } onCancel: {
            Task { @MainActor in
                self.finish(with: .failure(CancellationError()))
            }
        }
    }

    func webView(_ webView: WKWebView, didFinish navigation: WKNavigation!) {
        finish(with: .success(()))
    }

    func webView(_ webView: WKWebView, didFail navigation: WKNavigation!, withError error: Error) {
        finish(with: .failure(error))
    }

    func webView(_ webView: WKWebView, didFailProvisionalNavigation navigation: WKNavigation!, withError error: Error) {
        finish(with: .failure(error))
    }

    func webViewWebContentProcessDidTerminate(_ webView: WKWebView) {
        finish(with: .failure(LocalAgentError.toolFailed("图片渲染进程异常终止")))
    }
}

struct BackgroundLLMToolCall: Codable, Sendable, Equatable {
    let id: String
    let name: String
    let arguments: String
}

struct BackgroundLLMReply: Sendable {
    let text: String
    let tools: [BackgroundLLMToolCall]
}

struct BackgroundLLMJob: Codable, Sendable {
    enum APIFormat: String, Codable, Sendable {
        case chatCompletions
        case openaiResponses
    }

    let jobID: String
    let sessionID: UUID
    let sessionTitle: String
    let generation: Int
    let apiFormat: APIFormat
    let continuationPrefix: String
    let writtenFiles: [String]
    let generatedImages: [String]
    let requestBodyPath: String
    let createdAt: TimeInterval
}

struct PendingBackgroundCompletion: Codable, Sendable {
    let jobID: String
    let sessionID: UUID
    let sessionTitle: String
    let text: String
    let writtenFiles: [String]
    let generatedImages: [String]
    let completedAt: TimeInterval
}

enum BackgroundLLMParser {
    nonisolated static func parse(
        data: Data,
        apiFormat: BackgroundLLMJob.APIFormat,
        continuationPrefix: String
    ) throws -> BackgroundLLMReply {
        switch apiFormat {
        case .chatCompletions:
            return try parseChatCompletions(data: data, continuationPrefix: continuationPrefix)
        case .openaiResponses:
            return try parseOpenAIResponses(data: data, continuationPrefix: continuationPrefix)
        }
    }

    nonisolated static func extractPartialText(
        data: Data,
        apiFormat: BackgroundLLMJob.APIFormat,
        continuationPrefix: String
    ) -> String? {
        guard let reply = try? parse(data: data, apiFormat: apiFormat, continuationPrefix: continuationPrefix),
              !reply.text.isEmpty
        else { return nil }
        return reply.text
    }

    nonisolated static func parseChatCompletions(
        data: Data,
        continuationPrefix: String
    ) throws -> BackgroundLLMReply {
        let raw = String(decoding: data, as: UTF8.self)
        var deltaText = ""
        var builders: [Int: (id: String?, name: String, arguments: String)] = [:]
        var parsedSSE = false

        for rawLine in raw.split(omittingEmptySubsequences: false, whereSeparator: \.isNewline) {
            let line = rawLine.trimmingCharacters(in: .whitespacesAndNewlines)
            guard line.hasPrefix("data:") else { continue }
            parsedSSE = true
            let payload = line.dropFirst(5).trimmingCharacters(in: .whitespaces)
            if payload == "[DONE]" { break }
            guard let object = try? JSONSerialization.jsonObject(with: Data(payload.utf8)) as? [String: Any] else {
                continue
            }
            if let err = object["error"] as? [String: Any],
               let msg = err["message"] as? String, !msg.isEmpty {
                throw LocalAgentError.provider(500, msg)
            }
            guard let choices = object["choices"] as? [[String: Any]],
                  let first = choices.first
            else { continue }
            if let delta = first["delta"] as? [String: Any] {
                if let piece = delta["content"] as? String, !piece.isEmpty {
                    deltaText += piece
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
            }
        }

        if !parsedSSE,
           let object = try? JSONSerialization.jsonObject(with: data) as? [String: Any] {
            if let err = object["error"] as? [String: Any],
               let msg = err["message"] as? String, !msg.isEmpty {
                throw LocalAgentError.provider(500, msg)
            }
            if let choices = object["choices"] as? [[String: Any]],
               let first = choices.first,
               let message = first["message"] as? [String: Any] {
                if let content = message["content"] as? String {
                    deltaText = content
                }
                if let calls = message["tool_calls"] as? [[String: Any]] {
                    for (idx, call) in calls.enumerated() {
                        let id = call["id"] as? String
                        let fn = call["function"] as? [String: Any]
                        let name = fn?["name"] as? String ?? ""
                        let args = fn?["arguments"] as? String ?? "{}"
                        builders[idx] = (id: id, name: name, arguments: args)
                    }
                }
            }
        }

        let finalText = continuationPrefix.isEmpty
            ? deltaText
            : LocalAgent.mergeContinuation(prefix: continuationPrefix, continuation: deltaText)
        let tools: [BackgroundLLMToolCall] = builders.keys.sorted().compactMap { index in
            guard let entry = builders[index], !entry.name.isEmpty else { return nil }
            let trimmedArgs = entry.arguments.trimmingCharacters(in: .whitespacesAndNewlines)
            return BackgroundLLMToolCall(
                id: entry.id ?? UUID().uuidString,
                name: entry.name,
                arguments: trimmedArgs.isEmpty ? "{}" : trimmedArgs
            )
        }
        return BackgroundLLMReply(text: finalText, tools: tools)
    }

    nonisolated static func parseOpenAIResponses(
        data: Data,
        continuationPrefix: String
    ) throws -> BackgroundLLMReply {
        let raw = String(decoding: data, as: UTF8.self)
        var deltaText = ""
        var callOrder: [String] = []
        var callsByItemID: [String: (callID: String, name: String, arguments: String)] = [:]
        var parsedSSE = false

        for rawLine in raw.split(omittingEmptySubsequences: false, whereSeparator: \.isNewline) {
            let line = rawLine.trimmingCharacters(in: .whitespacesAndNewlines)
            guard line.hasPrefix("data:") else { continue }
            parsedSSE = true
            let payload = line.dropFirst(5).trimmingCharacters(in: .whitespaces)
            if payload == "[DONE]" { break }
            guard let event = try? JSONSerialization.jsonObject(with: Data(payload.utf8)) as? [String: Any],
                  let eventType = event["type"] as? String
            else { continue }

            switch eventType {
            case "response.output_text.delta":
                if let delta = event["delta"] as? String, !delta.isEmpty {
                    deltaText += delta
                }
            case "response.output_text.done":
                if deltaText.isEmpty, let full = event["text"] as? String, !full.isEmpty {
                    deltaText = full
                }
            case "response.output_item.added":
                if let item = event["item"] as? [String: Any],
                   item["type"] as? String == "function_call" {
                    let itemID = (item["id"] as? String) ?? (item["call_id"] as? String) ?? UUID().uuidString
                    let callID = (item["call_id"] as? String) ?? itemID
                    let name = item["name"] as? String ?? ""
                    let args = item["arguments"] as? String ?? ""
                    if callsByItemID[itemID] == nil { callOrder.append(itemID) }
                    callsByItemID[itemID] = (callID: callID, name: name, arguments: args)
                }
            case "response.function_call_arguments.delta":
                if let itemID = event["item_id"] as? String,
                   let delta = event["delta"] as? String {
                    var entry = callsByItemID[itemID] ?? (callID: itemID, name: "", arguments: "")
                    if callsByItemID[itemID] == nil { callOrder.append(itemID) }
                    entry.arguments += delta
                    callsByItemID[itemID] = entry
                }
            case "response.output_item.done":
                if let item = event["item"] as? [String: Any],
                   item["type"] as? String == "function_call" {
                    let itemID = (item["id"] as? String) ?? (item["call_id"] as? String) ?? UUID().uuidString
                    let callID = (item["call_id"] as? String) ?? itemID
                    let name = item["name"] as? String ?? callsByItemID[itemID]?.name ?? ""
                    let args = item["arguments"] as? String ?? callsByItemID[itemID]?.arguments ?? "{}"
                    if callsByItemID[itemID] == nil { callOrder.append(itemID) }
                    callsByItemID[itemID] = (callID: callID, name: name, arguments: args)
                }
            case "response.completed", "response.done", "response.incomplete":
                if deltaText.isEmpty,
                   let resp = event["response"] as? [String: Any],
                   let output = resp["output"] as? [[String: Any]] {
                    let fallback = output.compactMap { item -> String? in
                        guard let content = item["content"] as? [[String: Any]] else { return nil }
                        let parts = content.compactMap { $0["text"] as? String }
                        return parts.isEmpty ? nil : parts.joined()
                    }.joined(separator: "\n")
                    if !fallback.isEmpty {
                        deltaText = fallback
                    }
                }
            case "response.failed", "error":
                let errObj = (event["response"] as? [String: Any])?["error"] as? [String: Any]
                    ?? event["error"] as? [String: Any]
                let msg = (errObj?["message"] as? String)
                    ?? (event["message"] as? String)
                    ?? "ChatGPT 返回异常"
                throw LocalAgentError.provider(500, msg)
            default:
                break
            }
        }

        if !parsedSSE,
           let resp = try? JSONSerialization.jsonObject(with: data) as? [String: Any] {
            if let err = resp["error"] as? [String: Any],
               let msg = err["message"] as? String, !msg.isEmpty {
                throw LocalAgentError.provider(500, msg)
            }
            if let output = resp["output"] as? [[String: Any]] {
                let fallback = output.compactMap { item -> String? in
                    guard let content = item["content"] as? [[String: Any]] else { return nil }
                    let parts = content.compactMap { $0["text"] as? String }
                    return parts.isEmpty ? nil : parts.joined()
                }.joined(separator: "\n")
                if !fallback.isEmpty {
                    deltaText = fallback
                }
            }
        }

        let finalText = continuationPrefix.isEmpty
            ? deltaText
            : LocalAgent.mergeContinuation(prefix: continuationPrefix, continuation: deltaText)
        let tools: [BackgroundLLMToolCall] = callOrder.compactMap { itemID in
            guard let entry = callsByItemID[itemID], !entry.name.isEmpty else { return nil }
            let trimmedArgs = entry.arguments.trimmingCharacters(in: .whitespacesAndNewlines)
            return BackgroundLLMToolCall(
                id: entry.callID,
                name: entry.name,
                arguments: trimmedArgs.isEmpty ? "{}" : trimmedArgs
            )
        }
        return BackgroundLLMReply(text: finalText, tools: tools)
    }
}

/// System-managed `URLSessionConfiguration.background` runner for local LLM
/// completions so long generations (>30s, such as novel chapters or deep
/// reasoning) keep running inside `nsurlsessiond` after the user switches away
/// or locks the screen, then wake Miao to persist the reply and fire a local
/// completion notification outside the app.
final class BackgroundLLMManager: NSObject, URLSessionTaskDelegate, URLSessionDataDelegate, @unchecked Sendable {
    static let shared = BackgroundLLMManager()
    static let sessionIdentifier = "dev.miao.local.bg-llm"

    private static let writeOptions: Data.WritingOptions = [
        .atomic,
        .completeFileProtectionUntilFirstUserAuthentication,
    ]

    private let lock = NSLock()
    private var jobsByID: [String: BackgroundLLMJob] = [:]
    private var continuationsByJobID: [String: CheckedContinuation<BackgroundLLMReply, Error>] = [:]
    private var partialHandlersByJobID: [String: @Sendable (String) -> Void] = [:]
    private var lastPartialEmitAt: [String: CFAbsoluteTime] = [:]
    private var activeTasksByJobID: [String: URLSessionUploadTask] = [:]
    private var buffersByJobID: [String: Data] = [:]
    private var finalizingJobIDs: Set<String> = []
    private var waitingFinishIdentifiers: Set<String> = []

    @MainActor private var completionHandlers: [String: () -> Void] = [:]
    @MainActor private var pendingCompletionObserver: (() -> Void)?

    private lazy var session: URLSession = {
        let config = URLSessionConfiguration.background(withIdentifier: Self.sessionIdentifier)
        config.isDiscretionary = false
        config.sessionSendsLaunchEvents = true
        config.waitsForConnectivity = true
        config.allowsExpensiveNetworkAccess = true
        config.allowsConstrainedNetworkAccess = true
        config.shouldUseExtendedBackgroundIdleMode = true
        config.timeoutIntervalForRequest = 900
        config.timeoutIntervalForResource = 3600
        config.urlCache = nil
        config.requestCachePolicy = .reloadIgnoringLocalCacheData
        let queue = OperationQueue()
        queue.maxConcurrentOperationCount = 1
        return URLSession(configuration: config, delegate: self, delegateQueue: queue)
    }()

    private static var baseDirectory: URL {
        FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
            .appendingPathComponent("LocalAgent", isDirectory: true)
    }
    private static var bodiesDirectory: URL {
        baseDirectory.appendingPathComponent("bg-llm-bodies", isDirectory: true)
    }
    private static var jobsURL: URL {
        baseDirectory.appendingPathComponent("bg-llm-jobs.json")
    }
    private static var pendingCompletionsURL: URL {
        baseDirectory.appendingPathComponent("bg-llm-completions.json")
    }

    private override init() {
        super.init()
        loadPersistedJobsLocked()
    }

    @MainActor
    func registerPendingCompletionObserver(_ observer: @escaping () -> Void) {
        pendingCompletionObserver = observer
    }

    @MainActor
    func handleBackgroundEvents(identifier: String, completionHandler: @escaping () -> Void) {
        guard identifier == Self.sessionIdentifier else {
            completionHandler()
            return
        }
        completionHandlers[identifier] = completionHandler
        _ = session
        // Safety deadline so iOS's background completion handler can never leak.
        Task { @MainActor [weak self] in
            try? await Task.sleep(for: .seconds(28))
            self?.finishBackgroundEvents(identifier: identifier)
        }
    }

    @MainActor
    private func finishBackgroundEvents(identifier: String) {
        guard let handler = completionHandlers.removeValue(forKey: identifier) else { return }
        handler()
    }

    func run(
        jobID: String,
        request: URLRequest,
        bodyData: Data,
        sessionID: UUID,
        sessionTitle: String,
        generation: Int,
        apiFormat: BackgroundLLMJob.APIFormat,
        continuationPrefix: String,
        writtenFiles: [String],
        generatedImages: [String],
        onTaskResumed: @escaping @Sendable () -> Void,
        onPartialText: @escaping @Sendable (String) -> Void
    ) async throws -> BackgroundLLMReply {
        let bodyFileURL = try stageBodyFile(jobID: jobID, data: bodyData)
        var uploadRequest = request
        uploadRequest.httpBody = nil
        uploadRequest.httpBodyStream = nil

        let job = BackgroundLLMJob(
            jobID: jobID,
            sessionID: sessionID,
            sessionTitle: sessionTitle,
            generation: generation,
            apiFormat: apiFormat,
            continuationPrefix: continuationPrefix,
            writtenFiles: writtenFiles,
            generatedImages: generatedImages,
            requestBodyPath: bodyFileURL.path,
            createdAt: Date().timeIntervalSince1970
        )

        let task = session.uploadTask(with: uploadRequest, fromFile: bodyFileURL)
        task.taskDescription = jobID
        task.priority = URLSessionTask.highPriority
        task.earliestBeginDate = nil

        return try await withTaskCancellationHandler {
            try await withCheckedThrowingContinuation { continuation in
                lock.lock()
                jobsByID[jobID] = job
                continuationsByJobID[jobID] = continuation
                partialHandlersByJobID[jobID] = onPartialText
                activeTasksByJobID[jobID] = task
                buffersByJobID[jobID] = Data()
                persistJobsLocked()
                lock.unlock()
                task.resume()
                onTaskResumed()
            }
        } onCancel: {
            self.cancel(jobID: jobID)
        }
    }

    func receivedBytes(for jobID: String) -> Int {
        lock.lock()
        defer { lock.unlock() }
        return buffersByJobID[jobID]?.count ?? 0
    }

    func cancel(jobID: String) {
        lock.lock()
        let task = activeTasksByJobID.removeValue(forKey: jobID)
        let continuation = continuationsByJobID.removeValue(forKey: jobID)
        let job = jobsByID.removeValue(forKey: jobID)
        partialHandlersByJobID.removeValue(forKey: jobID)
        lastPartialEmitAt.removeValue(forKey: jobID)
        buffersByJobID.removeValue(forKey: jobID)
        persistJobsLocked()
        lock.unlock()

        task?.cancel()
        if let path = job?.requestBodyPath {
            try? FileManager.default.removeItem(atPath: path)
        }
        continuation?.resume(throwing: CancellationError())
        markJobFinalized(jobID)
    }

    func markJobFinalized(_ jobID: String) {
        lock.lock()
        let removed = finalizingJobIDs.remove(jobID) != nil
        var identifiersToFinish: [String] = []
        if removed, finalizingJobIDs.isEmpty, !waitingFinishIdentifiers.isEmpty {
            identifiersToFinish = Array(waitingFinishIdentifiers)
            waitingFinishIdentifiers.removeAll()
        }
        lock.unlock()

        if !identifiersToFinish.isEmpty {
            Task { @MainActor [weak self] in
                guard let self else { return }
                for identifier in identifiersToFinish {
                    self.finishBackgroundEvents(identifier: identifier)
                }
            }
        }
    }

    func drainPendingCompletions() -> [PendingBackgroundCompletion] {
        lock.lock()
        defer { lock.unlock() }
        guard let data = try? Data(contentsOf: Self.pendingCompletionsURL),
              let items = try? JSONDecoder().decode([PendingBackgroundCompletion].self, from: data),
              !items.isEmpty
        else { return [] }
        try? FileManager.default.removeItem(at: Self.pendingCompletionsURL)
        return items
    }

    private func appendPendingCompletion(_ item: PendingBackgroundCompletion) {
        lock.lock()
        defer { lock.unlock() }
        var items: [PendingBackgroundCompletion] = []
        if let data = try? Data(contentsOf: Self.pendingCompletionsURL),
           let existing = try? JSONDecoder().decode([PendingBackgroundCompletion].self, from: data) {
            items = existing
        }
        if !items.contains(where: { $0.jobID == item.jobID }) {
            items.append(item)
            try? FileManager.default.createDirectory(at: Self.baseDirectory, withIntermediateDirectories: true)
            if let encoded = try? JSONEncoder().encode(items) {
                try? encoded.write(to: Self.pendingCompletionsURL, options: Self.writeOptions)
            }
        }
    }

    private func stageBodyFile(jobID: String, data: Data) throws -> URL {
        try FileManager.default.createDirectory(at: Self.bodiesDirectory, withIntermediateDirectories: true)
        let dest = Self.bodiesDirectory.appendingPathComponent("\(jobID).json")
        if FileManager.default.fileExists(atPath: dest.path) {
            try? FileManager.default.removeItem(at: dest)
        }
        try data.write(to: dest, options: Self.writeOptions)
        return dest
    }

    private func loadPersistedJobsLocked() {
        guard let data = try? Data(contentsOf: Self.jobsURL),
              let stored = try? JSONDecoder().decode([String: BackgroundLLMJob].self, from: data)
        else { return }
        let cutoff = Date().timeIntervalSince1970 - 6 * 3600
        var active: [String: BackgroundLLMJob] = [:]
        for (id, job) in stored {
            if job.createdAt >= cutoff {
                active[id] = job
            } else {
                try? FileManager.default.removeItem(atPath: job.requestBodyPath)
            }
        }
        jobsByID = active
        if active.count != stored.count {
            persistJobsLocked()
        }
    }

    private func persistJobsLocked() {
        try? FileManager.default.createDirectory(at: Self.baseDirectory, withIntermediateDirectories: true)
        if jobsByID.isEmpty {
            try? FileManager.default.removeItem(at: Self.jobsURL)
            return
        }
        if let data = try? JSONEncoder().encode(jobsByID) {
            try? data.write(to: Self.jobsURL, options: Self.writeOptions)
        }
    }

    // MARK: URLSessionDataDelegate & URLSessionTaskDelegate

    func urlSession(_ session: URLSession, dataTask: URLSessionDataTask, didReceive data: Data) {
        guard let jobID = dataTask.taskDescription, !jobID.isEmpty else { return }
        lock.lock()
        buffersByJobID[jobID, default: Data()].append(data)
        let job = jobsByID[jobID]
        let partialHandler = partialHandlersByJobID[jobID]
        let now = CFAbsoluteTimeGetCurrent()
        let shouldEmit = partialHandler != nil && (now - (lastPartialEmitAt[jobID] ?? 0) >= 0.15)
        let snapshotData: Data? = shouldEmit ? buffersByJobID[jobID] : nil
        if shouldEmit {
            lastPartialEmitAt[jobID] = now
        }
        lock.unlock()

        if let job, let partialHandler, let snapshotData,
           let partialText = BackgroundLLMParser.extractPartialText(
               data: snapshotData,
               apiFormat: job.apiFormat,
               continuationPrefix: job.continuationPrefix
           ) {
            partialHandler(partialText)
        }
    }

    func urlSession(_ session: URLSession, task: URLSessionTask, didCompleteWithError error: Error?) {
        guard let jobID = task.taskDescription, !jobID.isEmpty else { return }
        lock.lock()
        let job = jobsByID.removeValue(forKey: jobID)
        let continuation = continuationsByJobID.removeValue(forKey: jobID)
        let partialHandler = partialHandlersByJobID.removeValue(forKey: jobID)
        lastPartialEmitAt.removeValue(forKey: jobID)
        activeTasksByJobID.removeValue(forKey: jobID)
        let body = buffersByJobID.removeValue(forKey: jobID) ?? Data()
        persistJobsLocked()
        if job != nil || continuation != nil {
            finalizingJobIDs.insert(jobID)
        }
        lock.unlock()

        if let path = job?.requestBodyPath {
            try? FileManager.default.removeItem(atPath: path)
        }

        let result: Result<BackgroundLLMReply, Error>
        if let error {
            if let job, let partialHandler, !body.isEmpty,
               let partialText = BackgroundLLMParser.extractPartialText(
                   data: body,
                   apiFormat: job.apiFormat,
                   continuationPrefix: job.continuationPrefix
               ) {
                partialHandler(partialText)
            }
            result = .failure(error)
        } else if let http = task.response as? HTTPURLResponse {
            if (200..<300).contains(http.statusCode) {
                if let job {
                    do {
                        let parsed = try BackgroundLLMParser.parse(
                            data: body,
                            apiFormat: job.apiFormat,
                            continuationPrefix: job.continuationPrefix
                        )
                        result = .success(parsed)
                    } catch {
                        result = .failure(error)
                    }
                } else {
                    result = .failure(LocalAgentError.badResponse)
                }
            } else {
                result = .failure(LocalAgentError.provider(http.statusCode, String(decoding: body.prefix(400), as: UTF8.self)))
            }
        } else {
            result = .failure(LocalAgentError.badResponse)
        }

        if let continuation {
            // App remained alive (suspended in memory); resume LocalAgent's active
            // run loop so it persists, syncs, schedules the completion notification,
            // and calls markJobFinalized(jobID). Arm a safety deadline so iOS's
            // background completion handler can never stall.
            switch result {
            case .success(let reply):
                continuation.resume(returning: reply)
            case .failure(let failure):
                continuation.resume(throwing: failure)
            }
            DispatchQueue.global().asyncAfter(deadline: .now() + 24) { [weak self] in
                self?.markJobFinalized(jobID)
            }
            return
        }

        // Cold background relaunch: app was evicted from memory while nsurlsessiond
        // completed the request. Persist the reply so LocalAgent ingests it cleanly
        // and fire the completion notification immediately while still in background.
        guard let job else {
            markJobFinalized(jobID)
            return
        }
        Task { @MainActor [weak self] in
            guard let self else { return }
            defer { self.markJobFinalized(jobID) }
            let finalText: String
            let completedCleanly: Bool
            switch result {
            case .success(let reply):
                let trimmed = reply.text.trimmingCharacters(in: .whitespacesAndNewlines)
                if !reply.tools.isEmpty {
                    finalText = trimmed.isEmpty
                        ? (job.continuationPrefix.isEmpty
                            ? "（后台需要继续执行本地工具，打开 Miao 后可继续）"
                            : job.continuationPrefix)
                        : reply.text
                    completedCleanly = false
                } else if !trimmed.isEmpty {
                    finalText = reply.text
                    completedCleanly = true
                } else {
                    finalText = job.continuationPrefix.isEmpty ? "（模型没有返回内容）" : job.continuationPrefix
                    completedCleanly = !job.continuationPrefix.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
                }
            case .failure:
                ContinuedTurnCoordinator.shared.endTurnDismiss(sessionID: job.sessionID)
                guard !job.continuationPrefix.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else {
                    return
                }
                finalText = job.continuationPrefix
                completedCleanly = false
            }

            let pending = PendingBackgroundCompletion(
                jobID: job.jobID,
                sessionID: job.sessionID,
                sessionTitle: job.sessionTitle,
                text: finalText,
                writtenFiles: job.writtenFiles,
                generatedImages: job.generatedImages,
                completedAt: Date().timeIntervalSince1970
            )
            self.appendPendingCompletion(pending)
            self.pendingCompletionObserver?()
            if completedCleanly {
                let alertedInIsland = await ContinuedTurnCoordinator.shared.endTurnCompleted(
                    sessionID: job.sessionID,
                    title: job.sessionTitle,
                    preview: finalText,
                    charCount: finalText.count
                )
                if !alertedInIsland {
                    await AppNotifications.shared.notifyLocalTaskCompletedAsync(
                        sessionID: job.sessionID,
                        title: job.sessionTitle,
                        preview: finalText
                    )
                }
            } else {
                ContinuedTurnCoordinator.shared.endTurnDismiss(sessionID: job.sessionID)
            }
        }
    }

    func urlSessionDidFinishEvents(forBackgroundURLSession session: URLSession) {
        guard let identifier = session.configuration.identifier else { return }
        lock.lock()
        let readyNow = finalizingJobIDs.isEmpty
        if !readyNow {
            waitingFinishIdentifiers.insert(identifier)
        }
        lock.unlock()

        if readyNow {
            Task { @MainActor [weak self] in
                self?.finishBackgroundEvents(identifier: identifier)
            }
        }
    }
}

/// Manages background keep-alive & Dynamic Island status for active local LLM turns:
/// - On iOS 26+, uses `BGContinuedProcessingTask` so user-initiated streaming
///   generations stay genuinely alive in background for minutes without hitting
///   the 30s `beginBackgroundTask` wall or `nsurlsessiond`'s background
///   discretionary deferral, updating the Dynamic Island character count live
///   with strictly monotonic, non-stalling progress (preventing false "Task Failed"
///   expirations on long outputs).
/// - On iOS < 26, falls back to Miao's compact ActivityKit Live Activity.
@MainActor @Observable
final class ContinuedTurnCoordinator {
    static let shared = ContinuedTurnCoordinator()
    static let liveActivityEnabledKey = "miao.dynamicIslandEnabled"

    var liveActivityEnabled: Bool {
        didSet {
            UserDefaults.standard.set(liveActivityEnabled, forKey: Self.liveActivityEnabledKey)
            if !liveActivityEnabled {
                endContinuedProcessingTask(title: nil, subtitle: nil)
                dismissAllActivities()
            }
        }
    }

    @ObservationIgnored var onExpired: (() -> Void)?

    @ObservationIgnored private var registered = false
    @ObservationIgnored private var turnActive = false
    @ObservationIgnored private var pendingContinuedSubmission = false
    @ObservationIgnored private var pendingSubmissionAt: CFAbsoluteTime = 0
    @ObservationIgnored private var activeTitle = "Miao 正在回复"
    @ObservationIgnored private var currentSubtitle = "正在生成回复…"
    @ObservationIgnored private var currentProgressUnits: Int64 = 500
    @ObservationIgnored private var activeContinuedTaskBox: AnyObject?
    @ObservationIgnored private var heartbeatTask: Task<Void, Never>?

    @ObservationIgnored private var activeActivityID: String?
    @ObservationIgnored private var activeSessionID: UUID?
    @ObservationIgnored private var lastUpdateAt: CFAbsoluteTime = 0
    @ObservationIgnored private var pendingDismissTask: Task<Void, Never>?

    /// Large unit space (100,000) so strictly monotonic progress updates can run
    /// every second for over an hour without ever flatlining at a ceiling and
    /// tripping iOS 26's stalled-progress watchdog ("任务失败").
    private static let totalProgressUnits: Int64 = 100_000

    private static var taskIdentifier: String {
        let bundleID = Bundle.main.bundleIdentifier ?? "dev.miao.remote"
        return "\(bundleID).local-turn.active"
    }

    private static var usesContinuedProcessingTask: Bool {
        #if compiler(>=6.2)
        if #available(iOS 26.0, *) {
            return true
        }
        #endif
        return false
    }

    var isContinuedProcessingActive: Bool {
        #if compiler(>=6.2)
        if #available(iOS 26.0, *) {
            if let handle = activeContinuedTaskBox as? ContinuedTaskHandle {
                return !handle.isCompleted
            }
        }
        #endif
        return false
    }

    private init() {
        if UserDefaults.standard.object(forKey: Self.liveActivityEnabledKey) == nil {
            self.liveActivityEnabled = true
        } else {
            self.liveActivityEnabled = UserDefaults.standard.bool(forKey: Self.liveActivityEnabledKey)
        }
    }

    func registerIfSupported() {
        guard !registered, AppTestConfiguration.runID == nil else { return }
        registered = true
        #if compiler(>=6.2)
        if #available(iOS 26.0, *) {
            _ = BGTaskScheduler.shared.register(forTaskWithIdentifier: Self.taskIdentifier, using: .main) { task in
                guard let continuedTask = task as? BGContinuedProcessingTask else {
                    task.setTaskCompleted(success: true)
                    return
                }
                let box = ContinuedTaskBox(value: continuedTask)
                MainActor.assumeIsolated {
                    ContinuedTurnCoordinator.shared.attach(box.value)
                }
            }
        }
        #endif
    }

    func cleanupStaleOnLaunch() {
        guard AppTestConfiguration.runID == nil else { return }
        dismissAllActivities()
    }

    func beginTurn(sessionID: UUID, title: String) {
        guard AppTestConfiguration.runID == nil else { return }
        pendingDismissTask?.cancel()
        pendingDismissTask = nil
        guard liveActivityEnabled else {
            endContinuedProcessingTask(title: nil, subtitle: nil)
            dismissAllActivities()
            return
        }

        let cleanTitle = Self.normalizedTitle(title)
        let displaySubtitle = cleanTitle.isEmpty ? "正在生成回复…" : cleanTitle
        activeSessionID = sessionID
        activeTitle = "Miao 正在回复"
        currentSubtitle = displaySubtitle
        turnActive = true
        lastUpdateAt = 0

        if Self.usesContinuedProcessingTask {
            // Never stack a duplicate custom ActivityKit pill alongside iOS 26's
            // BGContinuedProcessingTask Live Activity.
            dismissAllActivities(keepSessionID: true)
            #if compiler(>=6.2)
            if #available(iOS 26.0, *) {
                if let existing = activeContinuedTaskBox as? ContinuedTaskHandle, !existing.isCompleted {
                    advanceContinuedProgress(on: existing.task, subtitle: displaySubtitle)
                    startHeartbeat()
                    return
                }
                guard UIApplication.shared.applicationState != .background else { return }
                let now = CFAbsoluteTimeGetCurrent()
                if pendingContinuedSubmission, (now - pendingSubmissionAt) < 5.0 {
                    return
                }
                pendingContinuedSubmission = true
                pendingSubmissionAt = now
                let request = BGContinuedProcessingTaskRequest(
                    identifier: Self.taskIdentifier,
                    title: activeTitle,
                    subtitle: displaySubtitle
                )
                request.strategy = .fail
                do {
                    try BGTaskScheduler.shared.submit(request)
                } catch {
                    pendingContinuedSubmission = false
                }
            }
            #endif
            return
        }

        guard ActivityAuthorizationInfo().areActivitiesEnabled else { return }

        let sessionKey = sessionID.uuidString
        let runningState = MiaoTurnAttributes.ContentState(
            phase: .running,
            charCount: 0,
            detail: "正在思考…"
        )
        let content = ActivityContent(
            state: runningState,
            staleDate: Date().addingTimeInterval(60 * 60)
        )

        // Enforce a single Live Activity at a time so Dynamic Island never stacks duplicates.
        let existing = Activity<MiaoTurnAttributes>.activities
        var reusableID: String?
        var staleIDs: [String] = []
        for activity in existing {
            if reusableID == nil,
               activity.activityState == .active,
               activity.attributes.sessionID == sessionKey {
                reusableID = activity.id
            } else {
                staleIDs.append(activity.id)
            }
        }
        if !staleIDs.isEmpty {
            let idsToEnd = staleIDs
            Task {
                for id in idsToEnd {
                    await Self.endActivity(id: id, content: nil, dismissalPolicy: .immediate)
                }
            }
        }

        if let reusableID {
            activeActivityID = reusableID
            activeSessionID = sessionID
            lastUpdateAt = CFAbsoluteTimeGetCurrent()
            Task {
                await Self.updateActivity(id: reusableID, content: content)
            }
            return
        }

        guard UIApplication.shared.applicationState != .background else { return }
        let attributes = MiaoTurnAttributes(
            sessionID: sessionKey,
            sessionTitle: cleanTitle
        )
        if let created = try? Activity<MiaoTurnAttributes>.request(
            attributes: attributes,
            content: content,
            pushType: nil
        ) {
            activeActivityID = created.id
            activeSessionID = sessionID
            lastUpdateAt = CFAbsoluteTimeGetCurrent()
        }
    }

    func switchActiveSession(to sessionID: UUID, title: String, charCount: Int) {
        guard liveActivityEnabled, AppTestConfiguration.runID == nil else { return }
        let cleanTitle = Self.normalizedTitle(title)
        let subtitle = charCount > 0
            ? "已生成 \(charCount) 字…"
            : (cleanTitle.isEmpty ? "正在生成回复…" : cleanTitle)
        activeSessionID = sessionID
        currentSubtitle = subtitle
        if Self.usesContinuedProcessingTask {
            #if compiler(>=6.2)
            if #available(iOS 26.0, *) {
                if let handle = activeContinuedTaskBox as? ContinuedTaskHandle, !handle.isCompleted {
                    advanceContinuedProgress(on: handle.task, subtitle: subtitle)
                } else {
                    beginTurn(sessionID: sessionID, title: title)
                }
            }
            #endif
            return
        }
        beginTurn(sessionID: sessionID, title: title)
    }

    func updateProgress(sessionID: UUID, charCount: Int) {
        guard liveActivityEnabled, AppTestConfiguration.runID == nil else { return }
        if Self.usesContinuedProcessingTask {
            #if compiler(>=6.2)
            if #available(iOS 26.0, *) {
                guard activeSessionID == nil || activeSessionID == sessionID else { return }
                let subtitle = charCount > 0 ? "已生成 \(charCount) 字…" : "正在生成回复…"
                currentSubtitle = subtitle
                guard let handle = activeContinuedTaskBox as? ContinuedTaskHandle,
                      !handle.isCompleted
                else { return }
                let now = CFAbsoluteTimeGetCurrent()
                guard now - lastUpdateAt >= 1.0 else { return }
                lastUpdateAt = now
                advanceContinuedProgress(on: handle.task, subtitle: subtitle)
            }
            #endif
            return
        }
        guard activeSessionID == sessionID,
              let activityID = resolvedActivityID(for: sessionID)
        else { return }
        let now = CFAbsoluteTimeGetCurrent()
        guard now - lastUpdateAt >= 1.5 else { return }
        lastUpdateAt = now
        let state = MiaoTurnAttributes.ContentState(
            phase: .running,
            charCount: charCount,
            detail: charCount > 0 ? "已生成 \(charCount) 字…" : "正在生成回复…"
        )
        let content = ActivityContent(
            state: state,
            staleDate: Date().addingTimeInterval(60 * 60)
        )
        Task {
            await Self.updateActivity(id: activityID, content: content)
        }
    }

    func markBackgrounded(sessionID: UUID, charCount: Int) {
        guard liveActivityEnabled, AppTestConfiguration.runID == nil else { return }
        if Self.usesContinuedProcessingTask {
            #if compiler(>=6.2)
            if #available(iOS 26.0, *) {
                guard let handle = activeContinuedTaskBox as? ContinuedTaskHandle,
                      !handle.isCompleted
                else { return }
                let subtitle = charCount > 0 ? "已生成 \(charCount) 字，后台继续中…" : "正在后台继续生成…"
                advanceContinuedProgress(on: handle.task, subtitle: subtitle)
            }
            #endif
            return
        }
        guard let activityID = resolvedActivityID(for: sessionID) else { return }
        let state = MiaoTurnAttributes.ContentState(
            phase: .backgrounded,
            charCount: charCount,
            detail: charCount > 0 ? "已生成 \(charCount) 字，后台继续中…" : "正在后台继续生成…"
        )
        let content = ActivityContent(
            state: state,
            staleDate: Date().addingTimeInterval(60 * 60)
        )
        Task {
            await Self.updateActivity(id: activityID, content: content)
        }
    }

    /// Transitions the Dynamic Island to the completed state.
    /// Returns `true` only when a custom ActivityKit Live Activity expanded/alerted
    /// via `AlertConfiguration` so callers avoid firing a duplicate local banner.
    /// On iOS 26+ `BGContinuedProcessingTask`, returns `false` so `AppNotifications`
    /// delivers the completion banner/sound outside Miao cleanly.
    func endTurnCompleted(
        sessionID: UUID,
        title: String,
        preview: String,
        charCount: Int
    ) async -> Bool {
        guard AppTestConfiguration.runID == nil else { return false }
        if Self.usesContinuedProcessingTask {
            let finalSubtitle = charCount > 0 ? "共生成 \(charCount) 字" : "回复已完成"
            endContinuedProcessingTask(title: "Miao 回复已完成", subtitle: finalSubtitle)
            if activeSessionID == sessionID {
                activeSessionID = nil
            }
            dismissAllActivities()
            return false
        }

        let activityID = resolvedActivityID(for: sessionID)
        if activeSessionID == sessionID {
            activeActivityID = nil
            activeSessionID = nil
        }
        guard let activityID else {
            return false
        }

        let suppressed = AppNotifications.shared.shouldSuppressTaskNotification(
            kind: "local",
            localSessionID: sessionID.uuidString
        )
        let formattedPreview = AppNotifications.formatPreview(
            preview,
            fallback: charCount > 0 ? "共生成 \(charCount) 字" : "回复已完成"
        )
        let completedState = MiaoTurnAttributes.ContentState(
            phase: .completed,
            charCount: charCount,
            detail: formattedPreview
        )
        let completedContent = ActivityContent(
            state: completedState,
            staleDate: Date().addingTimeInterval(60)
        )

        if suppressed || !liveActivityEnabled {
            await Self.endActivity(id: activityID, content: completedContent, dismissalPolicy: .immediate)
            return false
        }

        let displayTitle = Self.normalizedTitle(title)
        let alertTitle = displayTitle.isEmpty ? "Miao 回复已完成" : "\(displayTitle) · 已完成"
        let alertConfig = AlertConfiguration(
            title: LocalizedStringResource(stringLiteral: alertTitle),
            body: LocalizedStringResource(stringLiteral: formattedPreview),
            sound: .default
        )
        await Self.updateActivity(id: activityID, content: completedContent, alertConfiguration: alertConfig)

        pendingDismissTask?.cancel()
        pendingDismissTask = Task { @MainActor [weak self] in
            try? await Task.sleep(for: .seconds(12))
            guard !Task.isCancelled else { return }
            await Self.endActivity(
                id: activityID,
                content: completedContent,
                dismissalPolicy: .after(Date().addingTimeInterval(30))
            )
            self?.pendingDismissTask = nil
        }
        return true
    }

    func endTurnDismiss(sessionID: UUID?) {
        guard AppTestConfiguration.runID == nil else { return }
        if Self.usesContinuedProcessingTask {
            endContinuedProcessingTask(title: "Miao 回复已结束", subtitle: "请回到 Miao 查看")
            if sessionID == nil || activeSessionID == sessionID {
                activeSessionID = nil
            }
            dismissAllActivities()
            return
        }
        if let sessionID {
            if activeSessionID == sessionID {
                activeActivityID = nil
                activeSessionID = nil
            }
            let key = sessionID.uuidString
            let ids = Activity<MiaoTurnAttributes>.activities
                .filter { $0.attributes.sessionID == key }
                .map(\.id)
            guard !ids.isEmpty else { return }
            Task {
                for id in ids {
                    await Self.endActivity(id: id, content: nil, dismissalPolicy: .immediate)
                }
            }
            return
        }
        dismissAllActivities()
    }

    func reconcileOnForeground(
        runningSessionIDs: Set<UUID>,
        activeSessionID targetSessionID: UUID?,
        activeTitle: String
    ) {
        guard AppTestConfiguration.runID == nil else { return }
        pendingDismissTask?.cancel()
        pendingDismissTask = nil
        if Self.usesContinuedProcessingTask {
            dismissAllActivities(keepSessionID: true)
            if runningSessionIDs.isEmpty || !liveActivityEnabled {
                endContinuedProcessingTask(title: nil, subtitle: nil)
                activeSessionID = nil
                return
            }
            if !isContinuedProcessingActive,
               let targetSessionID,
               UIApplication.shared.applicationState == .active {
                beginTurn(sessionID: targetSessionID, title: activeTitle)
            }
            return
        }

        let runningKeys = Set(runningSessionIDs.map(\.uuidString))
        var keptID: String?
        var keptSessionID: UUID?
        var staleIDs: [String] = []
        for activity in Activity<MiaoTurnAttributes>.activities {
            if liveActivityEnabled,
               keptID == nil,
               activity.activityState == .active,
               runningKeys.contains(activity.attributes.sessionID),
               activity.content.state.phase != .completed {
                keptID = activity.id
                keptSessionID = UUID(uuidString: activity.attributes.sessionID)
            } else {
                staleIDs.append(activity.id)
            }
        }
        if !staleIDs.isEmpty {
            let idsToEnd = staleIDs
            Task {
                for id in idsToEnd {
                    await Self.endActivity(id: id, content: nil, dismissalPolicy: .immediate)
                }
            }
        }
        if let keptID {
            activeActivityID = keptID
            activeSessionID = keptSessionID
            return
        }
        activeActivityID = nil
        activeSessionID = nil
        if liveActivityEnabled,
           let targetSessionID,
           UIApplication.shared.applicationState == .active {
            beginTurn(sessionID: targetSessionID, title: activeTitle)
        }
    }

    private func endContinuedProcessingTask(title: String?, subtitle: String?) {
        turnActive = false
        pendingContinuedSubmission = false
        stopHeartbeat()
        #if compiler(>=6.2)
        if #available(iOS 26.0, *) {
            if let handle = activeContinuedTaskBox as? ContinuedTaskHandle {
                activeContinuedTaskBox = nil
                handle.completeOnce(title: title, subtitle: subtitle)
            }
            BGTaskScheduler.shared.cancel(taskRequestWithIdentifier: Self.taskIdentifier)
        }
        #endif
    }

    private func nextContinuedProgressUnits() -> Int64 {
        let step: Int64
        if currentProgressUnits < 50_000 {
            step = 100
        } else if currentProgressUnits < 80_000 {
            step = 50
        } else if currentProgressUnits < 95_000 {
            step = 20
        } else if currentProgressUnits < 99_990 {
            step = 5
        } else {
            step = 1
        }
        currentProgressUnits = min(Self.totalProgressUnits - 1, currentProgressUnits + step)
        return currentProgressUnits
    }

    #if compiler(>=6.2)
    @available(iOS 26.0, *)
    private func advanceContinuedProgress(on task: BGContinuedProcessingTask, subtitle: String) {
        currentSubtitle = subtitle
        let next = nextContinuedProgressUnits()
        task.progress.completedUnitCount = next
        task.updateTitle(activeTitle, subtitle: subtitle)
    }

    @available(iOS 26.0, *)
    private func startHeartbeat() {
        stopHeartbeat()
        heartbeatTask = Task { @MainActor [weak self] in
            while let self, !Task.isCancelled, self.turnActive {
                try? await Task.sleep(for: .seconds(2))
                guard !Task.isCancelled,
                      self.turnActive,
                      let handle = self.activeContinuedTaskBox as? ContinuedTaskHandle,
                      !handle.isCompleted
                else { return }
                let now = CFAbsoluteTimeGetCurrent()
                if now - self.lastUpdateAt >= 1.8 {
                    self.lastUpdateAt = now
                    self.advanceContinuedProgress(on: handle.task, subtitle: self.currentSubtitle)
                }
            }
        }
    }

    private func stopHeartbeat() {
        heartbeatTask?.cancel()
        heartbeatTask = nil
    }

    @available(iOS 26.0, *)
    private struct ContinuedTaskBox: @unchecked Sendable {
        let value: BGContinuedProcessingTask
    }

    @available(iOS 26.0, *)
    private final class ContinuedTaskHandle: @unchecked Sendable {
        let id = UUID()
        let task: BGContinuedProcessingTask
        private let lock = NSLock()
        private var completed = false

        init(task: BGContinuedProcessingTask) {
            self.task = task
        }

        var isCompleted: Bool {
            lock.lock()
            defer { lock.unlock() }
            return completed
        }

        /// Atomically marks the `BGContinuedProcessingTask` complete at most once.
        /// Always finishes with `completedUnitCount == totalUnitCount` and `success: true`
        /// so SpringBoard never pins a sticky amber `!` ("任务失败") in Dynamic Island.
        @discardableResult
        func completeOnce(title: String? = nil, subtitle: String? = nil) -> Bool {
            lock.lock()
            if completed {
                lock.unlock()
                return false
            }
            completed = true
            lock.unlock()
            task.progress.completedUnitCount = task.progress.totalUnitCount
            if let title, let subtitle {
                task.updateTitle(title, subtitle: subtitle)
            }
            task.setTaskCompleted(success: true)
            return true
        }
    }

    @available(iOS 26.0, *)
    private func attach(_ task: BGContinuedProcessingTask) {
        pendingContinuedSubmission = false
        guard turnActive, liveActivityEnabled else {
            task.progress.totalUnitCount = Self.totalProgressUnits
            task.progress.completedUnitCount = Self.totalProgressUnits
            task.setTaskCompleted(success: true)
            return
        }
        if let previous = activeContinuedTaskBox as? ContinuedTaskHandle {
            activeContinuedTaskBox = nil
            previous.completeOnce()
        }
        let handle = ContinuedTaskHandle(task: task)
        activeContinuedTaskBox = handle
        currentProgressUnits = 500
        task.progress.totalUnitCount = Self.totalProgressUnits
        task.progress.completedUnitCount = currentProgressUnits
        task.updateTitle(activeTitle, subtitle: currentSubtitle)
        lastUpdateAt = CFAbsoluteTimeGetCurrent()
        startHeartbeat()

        let handleID = handle.id
        task.expirationHandler = { [weak handle] in
            guard let handle else { return }
            let didComplete = handle.completeOnce()
            guard didComplete else { return }
            Task { @MainActor in
                ContinuedTurnCoordinator.shared.handleContinuedTaskExpired(handleID: handleID)
            }
        }
    }

    @available(iOS 26.0, *)
    private func handleContinuedTaskExpired(handleID: UUID) {
        if let current = activeContinuedTaskBox as? ContinuedTaskHandle, current.id == handleID {
            activeContinuedTaskBox = nil
        }
        pendingContinuedSubmission = false
        stopHeartbeat()
        onExpired?()
    }
    #else
    private func stopHeartbeat() {
        heartbeatTask?.cancel()
        heartbeatTask = nil
    }
    #endif

    private func dismissAllActivities(keepSessionID: Bool = false) {
        pendingDismissTask?.cancel()
        pendingDismissTask = nil
        activeActivityID = nil
        if !keepSessionID {
            activeSessionID = nil
        }
        let ids = Activity<MiaoTurnAttributes>.activities.map(\.id)
        guard !ids.isEmpty else { return }
        Task {
            for id in ids {
                await Self.endActivity(id: id, content: nil, dismissalPolicy: .immediate)
            }
        }
    }

    private func resolvedActivityID(for sessionID: UUID) -> String? {
        if let activeActivityID,
           Activity<MiaoTurnAttributes>.activities.contains(where: {
               $0.id == activeActivityID
                   && $0.attributes.sessionID == sessionID.uuidString
                   && $0.activityState == .active
           }) {
            return activeActivityID
        }
        return Activity<MiaoTurnAttributes>.activities.first {
            $0.attributes.sessionID == sessionID.uuidString && $0.activityState == .active
        }?.id
    }

    private nonisolated static func updateActivity(
        id: String,
        content: ActivityContent<MiaoTurnAttributes.ContentState>,
        alertConfiguration: AlertConfiguration? = nil
    ) async {
        guard let activity = Activity<MiaoTurnAttributes>.activities.first(where: { $0.id == id }) else {
            return
        }
        await activity.update(content, alertConfiguration: alertConfiguration)
    }

    private nonisolated static func endActivity(
        id: String,
        content: ActivityContent<MiaoTurnAttributes.ContentState>?,
        dismissalPolicy: ActivityUIDismissalPolicy
    ) async {
        guard let activity = Activity<MiaoTurnAttributes>.activities.first(where: { $0.id == id }) else {
            return
        }
        await activity.end(content, dismissalPolicy: dismissalPolicy)
    }

    private static func normalizedTitle(_ raw: String) -> String {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        if trimmed.isEmpty || trimmed == "新对话" { return "" }
        return trimmed
    }
}

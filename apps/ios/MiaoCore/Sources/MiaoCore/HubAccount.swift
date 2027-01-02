import Foundation
import Security
import CryptoKit

public enum HubAccountError: Error, Equatable {
    case invalidEndpoint, invalidCredentials, authenticationRequired, rejected(Int), malformed, superseded
    case storage(Int32)
}

public struct HubAccountProfile: Codable, Sendable, Equatable {
    public let id: String
    public let name: String?
    public let email: String?

    public init(id: String, name: String? = nil, email: String? = nil) {
        self.id = id
        self.name = name
        self.email = email
    }

    public var displayName: String {
        if let name, !name.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            return name
        }
        if let email, !email.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            return email
        }
        return String(id.prefix(12))
    }
}

public struct HubChatGroupSync: Codable, Sendable, Equatable {
    public let id: String
    public let name: String
    public let createdAt: Int64
    public let updatedAt: Int64
    public let deletedAt: Int64?

    public init(id: String, name: String, createdAt: Int64, updatedAt: Int64, deletedAt: Int64? = nil) {
        self.id = id.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        self.name = name
        self.createdAt = createdAt
        self.updatedAt = updatedAt
        self.deletedAt = deletedAt
    }
}

public struct HubChatMessageSync: Codable, Sendable, Equatable {
    public let id: String
    public let role: String
    public let text: String
    public let toolName: String?
    public let images: [String]
    public let files: [String]
    public let fileBlobs: [String: String]
    public let fileRefs: [String: String]
    public let attachmentContext: String?
    public let createdAtMs: Int64?

    public init(
        id: String,
        role: String,
        text: String,
        toolName: String? = nil,
        images: [String] = [],
        files: [String] = [],
        fileBlobs: [String: String] = [:],
        fileRefs: [String: String] = [:],
        attachmentContext: String? = nil,
        createdAtMs: Int64? = nil
    ) {
        self.id = id.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        self.role = role
        self.text = text
        self.toolName = toolName
        self.images = images
        self.files = files
        self.fileBlobs = fileBlobs
        self.fileRefs = fileRefs
        self.attachmentContext = attachmentContext
        self.createdAtMs = createdAtMs
    }

    private enum CodingKeys: String, CodingKey {
        case id, role, text, toolName, images, files, fileBlobs, fileRefs, attachmentContext, createdAtMs
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        id = try container.decode(String.self, forKey: .id).trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        role = try container.decode(String.self, forKey: .role)
        text = try container.decodeIfPresent(String.self, forKey: .text) ?? ""
        toolName = try container.decodeIfPresent(String.self, forKey: .toolName)
        images = try container.decodeIfPresent([String].self, forKey: .images) ?? []
        files = try container.decodeIfPresent([String].self, forKey: .files) ?? []
        fileBlobs = try container.decodeIfPresent([String: String].self, forKey: .fileBlobs) ?? [:]
        fileRefs = try container.decodeIfPresent([String: String].self, forKey: .fileRefs) ?? [:]
        attachmentContext = try container.decodeIfPresent(String.self, forKey: .attachmentContext)
        createdAtMs = try container.decodeIfPresent(Int64.self, forKey: .createdAtMs)
    }

    public func encode(to encoder: Encoder) throws {
        var container = encoder.container(keyedBy: CodingKeys.self)
        try container.encode(id, forKey: .id)
        try container.encode(role, forKey: .role)
        try container.encode(text, forKey: .text)
        try container.encodeIfPresent(toolName, forKey: .toolName)
        try container.encode(images, forKey: .images)
        try container.encode(files, forKey: .files)
        if !fileBlobs.isEmpty {
            try container.encode(fileBlobs, forKey: .fileBlobs)
        }
        if !fileRefs.isEmpty {
            try container.encode(fileRefs, forKey: .fileRefs)
        }
        try container.encodeIfPresent(attachmentContext, forKey: .attachmentContext)
        try container.encodeIfPresent(createdAtMs, forKey: .createdAtMs)
    }
}

public struct HubChatSessionSync: Codable, Sendable, Equatable {
    public let id: String
    public let title: String
    public let groupId: String?
    public let createdAt: Int64
    public let updatedAt: Int64
    public let lastInputAt: Int64?
    public let archivedAt: Int64?
    public let deletedAt: Int64?
    public let messages: [HubChatMessageSync]

    public init(
        id: String,
        title: String,
        groupId: String? = nil,
        createdAt: Int64,
        updatedAt: Int64,
        lastInputAt: Int64? = nil,
        archivedAt: Int64? = nil,
        deletedAt: Int64? = nil,
        messages: [HubChatMessageSync] = []
    ) {
        self.id = id.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        self.title = title
        let normalizedGroup = groupId?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        self.groupId = (normalizedGroup?.isEmpty == false) ? normalizedGroup : nil
        self.createdAt = createdAt
        self.updatedAt = updatedAt
        self.lastInputAt = lastInputAt
        self.archivedAt = archivedAt
        self.deletedAt = deletedAt
        self.messages = messages
    }

    private enum CodingKeys: String, CodingKey {
        case id, title, groupId, groupID, createdAt, updatedAt, lastInputAt, archivedAt, deletedAt, messages
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        id = try container.decode(String.self, forKey: .id).trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        title = try container.decodeIfPresent(String.self, forKey: .title) ?? ""
        let rawGroup = try container.decodeIfPresent(String.self, forKey: .groupId)
            ?? container.decodeIfPresent(String.self, forKey: .groupID)
        let normalizedGroup = rawGroup?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        groupId = (normalizedGroup?.isEmpty == false) ? normalizedGroup : nil
        updatedAt = try container.decodeIfPresent(Int64.self, forKey: .updatedAt) ?? 0
        createdAt = try container.decodeIfPresent(Int64.self, forKey: .createdAt) ?? updatedAt
        lastInputAt = try container.decodeIfPresent(Int64.self, forKey: .lastInputAt)
        archivedAt = try container.decodeIfPresent(Int64.self, forKey: .archivedAt)
        deletedAt = try container.decodeIfPresent(Int64.self, forKey: .deletedAt)
        messages = try container.decodeIfPresent([HubChatMessageSync].self, forKey: .messages) ?? []
    }

    public func encode(to encoder: Encoder) throws {
        var container = encoder.container(keyedBy: CodingKeys.self)
        try container.encode(id, forKey: .id)
        try container.encode(title, forKey: .title)
        try container.encodeIfPresent(groupId, forKey: .groupId)
        try container.encode(createdAt, forKey: .createdAt)
        try container.encode(updatedAt, forKey: .updatedAt)
        try container.encodeIfPresent(lastInputAt, forKey: .lastInputAt)
        try container.encodeIfPresent(archivedAt, forKey: .archivedAt)
        try container.encodeIfPresent(deletedAt, forKey: .deletedAt)
        try container.encode(messages, forKey: .messages)
    }
}

public struct HubChatSyncResult: Decodable, Sendable, Equatable {
    public let serverTime: Int64
    public let groups: [HubChatGroupSync]
    public let sessions: [HubChatSessionSync]

    public init(serverTime: Int64, groups: [HubChatGroupSync], sessions: [HubChatSessionSync]) {
        self.serverTime = serverTime
        self.groups = groups
        self.sessions = sessions
    }
}

public struct HubDirectoryHost: Decodable, Sendable, Equatable, Identifiable {
    public let hostID: String
    public let name: String
    public let publicKey: String
    public let createdAt: Int64
    public let revokedAt: Int64?
    public let online: Bool
    public let runtimeID: String?
    public var id: String { hostID + ":" + (runtimeID ?? "offline") }
}

public struct MiaoWalletSnapshot: Codable, Sendable, Equatable {
    public let providerID: String
    public let displayName: String
    public let baseURL: String
    public let apiType: String
    public let apiKey: String
    public let models: [String]
    public let userName: String
    public let currency: String
    public let used: Double
    public let limit: Double?
    public let topupURL: String

    public init(
        providerID: String,
        displayName: String,
        baseURL: String,
        apiType: String,
        apiKey: String,
        models: [String],
        userName: String,
        currency: String,
        used: Double,
        limit: Double?,
        topupURL: String
    ) {
        self.providerID = providerID
        self.displayName = displayName
        self.baseURL = baseURL
        self.apiType = apiType
        self.apiKey = apiKey
        self.models = models
        self.userName = userName
        self.currency = currency
        self.used = used
        self.limit = limit
        self.topupURL = topupURL
    }

    public var remaining: Double? {
        guard let limit, limit.isFinite, limit >= 0 else { return nil }
        return max(0, limit - max(0, used))
    }

    public var usedFraction: Double? {
        guard let limit, limit.isFinite, limit > 0 else { return nil }
        return min(1, max(0, max(0, used) / limit))
    }

    public var currencySymbol: String {
        let code = currency.trimmingCharacters(in: .whitespacesAndNewlines).uppercased()
        if code == "CNY" || code == "RMB" { return "¥" }
        if code == "EUR" { return "€" }
        if code == "USD" { return "$" }
        return code.isEmpty ? "¥" : code + " "
    }

    public var headlineLabel: String {
        remaining != nil ? "可用余额" : "累计已用"
    }

    public var formattedHeadlineAmount: String {
        Self.formatAmount(remaining ?? max(0, used), symbol: currencySymbol)
    }

    public var detailSummary: String {
        if let limit, limit.isFinite, limit >= 0 {
            return "已用 \(Self.formatAmount(max(0, used), symbol: currencySymbol)) / 总额度 \(Self.formatAmount(limit, symbol: currencySymbol))"
        }
        return "按量计费 · 免配 API Key"
    }

    private static func formatAmount(_ value: Double, symbol: String) -> String {
        let safe = value.isFinite ? max(0, value) : 0
        if safe > 0 && safe < 0.01 {
            return String(format: "%@%.4f", symbol, safe)
        }
        return String(format: "%@%.2f", symbol, safe)
    }
}

/// Volcengine Ark / miao.biz peak & off-peak window in Beijing Time (UTC+8).
/// Peak: Mon–Fri 09:00–12:00 and 14:00–18:00 UTC+8 (no public-holiday exemption).
/// Off-peak: all other hours and weekends (50% of peak rate on DeepSeek-V4.1-Flash).
public struct MiaoPricingWindow: Equatable, Sendable {
    public let isPeak: Bool
    public let shortLabel: String
    public let badgeLabel: String
    public let nextChangeText: String
    public let rateSummary: String
    public let scheduleNote: String

    public static func current(at date: Date = Date()) -> MiaoPricingWindow {
        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = TimeZone(secondsFromGMT: 8 * 3600)!
        let weekday = calendar.component(.weekday, from: date) // 1 = Sun, 2..6 = Mon..Fri, 7 = Sat
        let hour = calendar.component(.hour, from: date)
        let isWeekday = (2...6).contains(weekday)
        let isPeak = isWeekday && ((9..<12).contains(hour) || (14..<18).contains(hour))

        let nextChangeText: String
        if isWeekday && (9..<12).contains(hour) {
            nextChangeText = "12:00 切谷时"
        } else if isWeekday && (14..<18).contains(hour) {
            nextChangeText = "18:00 切谷时"
        } else if isWeekday && hour < 9 {
            nextChangeText = "09:00 切峰时"
        } else if isWeekday && (12..<14).contains(hour) {
            nextChangeText = "14:00 切峰时"
        } else if weekday == 6 || weekday == 7 || weekday == 1 {
            nextChangeText = "周一 09:00 切峰时"
        } else {
            nextChangeText = "明日 09:00 切峰时"
        }

        return MiaoPricingWindow(
            isPeak: isPeak,
            shortLabel: isPeak ? "峰" : "谷",
            badgeLabel: isPeak ? "峰时" : "谷时·半价",
            nextChangeText: nextChangeText,
            rateSummary: isPeak
                ? "DeepSeek-V4.1-Flash 输入 ¥1.50 / 输出 ¥6.00（7.5折起，每百万 Token）"
                : "DeepSeek-V4.1-Flash 输入 ¥0.75 / 输出 ¥3.00（谷时半价，7.5折起）",
            scheduleNote: "工作日 09:00–12:00、14:00–18:00（北京时间）为峰时，其余时段及周末为谷时。"
        )
    }
}

private final class HubAccountRedirects: NSObject, URLSessionTaskDelegate {
    func urlSession(_ session: URLSession, task: URLSessionTask,
                    willPerformHTTPRedirection response: HTTPURLResponse, newRequest request: URLRequest,
                    completionHandler: @escaping (URLRequest?) -> Void) {
        // Never forward an account password or bearer credential to another URL.
        completionHandler(nil)
    }
}

/// Account credentials authorize the opaque relay; the Agent's device grant still authorizes every RPC.
public actor HubAccount {
    public let origin: URL
    private let session: URLSession
    private let fileSession: URLSession
    private let relaySession: URLSession
    private let keychainService: String
    private var login: String?
    private var pendingLogout: String?
    private var access: (value: String, until: Date)?
    private var generation: UInt64 = 0
    private var verifiedProfile: (generation: UInt64, profile: HubAccountProfile)?
    private var cachedHosts: (generation: UInt64, at: Date, hosts: [HubDirectoryHost])?
    private var relaySockets: [URLSessionWebSocketTask] = []

    public init(origin: URL, keychainService: String = "miao.remote.hub-account",
                allowLoopbackHTTP: Bool = false) throws {
        guard var components = URLComponents(url: origin, resolvingAgainstBaseURL: false),
              components.user == nil, components.password == nil,
              components.query == nil, components.fragment == nil, components.path.isEmpty || components.path == "/",
              let scheme = components.scheme?.lowercased(), let host = components.host?.lowercased(), !host.isEmpty,
              components.port == nil || (1...65535).contains(components.port!),
              scheme == "https" || (allowLoopbackHTTP && scheme == "http"
                && ["localhost", "127.0.0.1", "::1", "[::1]"].contains(host)) else {
            throw HubAccountError.invalidEndpoint
        }
        components.scheme = scheme
        components.host = host
        components.path = ""
        if (scheme == "https" && components.port == 443)
            || (scheme == "http" && components.port == 80) { components.port = nil }
        guard let normalized = components.url else { throw HubAccountError.invalidEndpoint }
        self.origin = normalized
        self.keychainService = keychainService
        let configuration = URLSessionConfiguration.ephemeral
        configuration.httpShouldSetCookies = false
        configuration.httpCookieStorage = nil
        configuration.urlCache = nil
        configuration.timeoutIntervalForRequest = 30
        configuration.timeoutIntervalForResource = 45
        self.session = URLSession(configuration: configuration, delegate: HubAccountRedirects(), delegateQueue: nil)
        let fileConfiguration = URLSessionConfiguration.ephemeral
        fileConfiguration.httpShouldSetCookies = false
        fileConfiguration.httpCookieStorage = nil
        fileConfiguration.urlCache = nil
        fileConfiguration.timeoutIntervalForRequest = 60
        fileConfiguration.timeoutIntervalForResource = 300
        self.fileSession = URLSession(configuration: fileConfiguration, delegate: HubAccountRedirects(), delegateQueue: nil)
        let relayConfiguration = URLSessionConfiguration.ephemeral
        relayConfiguration.httpShouldSetCookies = false
        relayConfiguration.httpCookieStorage = nil
        relayConfiguration.urlCache = nil
        relayConfiguration.timeoutIntervalForRequest = 120
        // The HTTP account resource deadline must not terminate a foreground relay after twenty seconds.
        relayConfiguration.timeoutIntervalForResource = 30 * 24 * 60 * 60
        self.relaySession = URLSession(configuration: relayConfiguration, delegate: HubAccountRedirects(), delegateQueue: nil)
    }

    public func restore() throws -> Bool {
        guard login == nil else { return true }
        var query = keychainQuery
        query[kSecReturnData as String] = true
        query[kSecMatchLimit as String] = kSecMatchLimitOne
        var item: CFTypeRef?
        let status = SecItemCopyMatching(query as CFDictionary, &item)
        if status == errSecItemNotFound { return false }
        guard status == errSecSuccess else { throw HubAccountError.storage(status) }
        guard let data = item as? Data, let credential = String(data: data, encoding: .utf8),
              Self.validCredential(credential) else { throw HubAccountError.malformed }
        login = credential
        if let deadline = Self.restoredAccessDeadline(for: credential) {
            access = (credential, deadline)
        }
        generation &+= 1
        return true
    }

    public func signIn(email: String, password: String) async throws {
        guard !email.isEmpty, email.utf8.count <= 320, !password.isEmpty, password.utf8.count <= 1024 else {
            throw HubAccountError.invalidCredentials
        }
        if pendingLogout != nil { try await signOut() }
        generation &+= 1
        let expected = generation
        let body = try JSONEncoder().encode(SignIn(email: email, password: password))
        let (_, response) = try await send("/api/auth/sign-in/email", body: body)
        guard let credential = response.value(forHTTPHeaderField: "set-auth-token"),
              Self.validCredential(credential) else { throw HubAccountError.malformed }
        guard generation == expected else {
            _ = try? await send("/api/auth/sign-out", credential: credential, body: Data("{}".utf8))
            throw HubAccountError.superseded
        }
        do { try save(credential) }
        catch {
            _ = try? await send("/api/auth/sign-out", credential: credential, body: Data("{}".utf8))
            throw error
        }
        login = credential
        access = nil
    }

    /// Ask the hub for the provider's authorize URL. The caller presents it and
    /// returns the one-time code from the app's callback scheme.
    public func oauthAuthorizeURL(provider: String, callbackURL: String) async throws -> URL {
        guard provider == "github" || provider == "google",
              let callback = URL(string: callbackURL), callback.scheme != nil else {
            throw HubAccountError.invalidEndpoint
        }
        let body = try JSONEncoder().encode(SocialSignIn(provider: provider, callbackURL: callbackURL))
        let (data, _) = try await send("/api/auth/sign-in/social", body: body, retryable: true)
        let start = try JSONDecoder().decode(SocialStart.self, from: data)
        guard let url = URL(string: start.url), url.scheme?.lowercased() == "https" else {
            throw HubAccountError.malformed
        }
        return url
    }

    /// Trade the provider's one-time code for an access token and sign in. An OAuth-only Hub
    /// has no password, so this is its native login entry.
    public func signInWithOAuth(code: String) async throws {
        guard !code.isEmpty, code.utf8.count <= 512 else { throw HubAccountError.malformed }
        if pendingLogout != nil { try await signOut() }
        generation &+= 1
        let expected = generation
        let body = try JSONEncoder().encode(Exchange(code: code, client: "ios"))
        let (data, _) = try await send("/api/auth/exchange", body: body, retryTransportOnly: true)
        let token = try JSONDecoder().decode(ExchangeResult.self, from: data).token
        guard generation == expected else { throw HubAccountError.superseded }
        guard Self.validCredential(token) else { throw HubAccountError.malformed }
        try save(token)
        login = token
        access = (token, Self.accessDeadline(for: token))
    }

    /// Sign in with phone number and password on mhub instances that support phone auth (`hub.miao.biz`).
    public func signInWithPhone(phone: String, password: String) async throws {
        let cleanPhone = phone.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !cleanPhone.isEmpty, cleanPhone.utf8.count <= 32, !password.isEmpty, password.utf8.count <= 1024 else {
            throw HubAccountError.invalidCredentials
        }
        if pendingLogout != nil { try await signOut() }
        generation &+= 1
        let expected = generation
        let body = try JSONEncoder().encode(PhoneSignIn(phone: cleanPhone, password: password, client: "ios"))
        let (data, _) = try await send("/api/auth/phone/login-password", body: body)
        let token = try JSONDecoder().decode(ExchangeResult.self, from: data).token
        guard generation == expected else { throw HubAccountError.superseded }
        guard Self.validCredential(token) else { throw HubAccountError.malformed }
        try save(token)
        login = token
        access = (token, Self.accessDeadline(for: token))
    }

    public static func walletOrigin(for hubOrigin: URL) -> URL? {
        guard let host = hubOrigin.host?.lowercased(), host.contains("miao.biz") else { return nil }
        return URL(string: "https://miao.biz")
    }

    /// Builds a web top-up URL on `miao.biz` synced with the currently signed-in
    /// Hub session via a client-only URL fragment (`#hub_token=...`), so Safari
    /// opens the web top-up page already signed into the exact same account
    /// without Apple In-App Purchase or sending the token in HTTP requests.
    public func authorizedTopupURL(baseTopupURL: String? = nil) async -> URL? {
        let trimmed = baseTopupURL?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        let raw = trimmed.isEmpty ? "https://miao.biz/zh/account/topup/" : trimmed
        guard var components = URLComponents(string: raw) else { return URL(string: raw) }
        guard let host = components.host?.lowercased(),
              host == "miao.biz" || host.hasSuffix(".miao.biz")
        else {
            return components.url
        }
        var items = components.queryItems ?? []
        if !items.contains(where: { $0.name == "source" }) {
            items.append(URLQueryItem(name: "source", value: "ios"))
        }
        components.queryItems = items
        if let token = try? await bearer(), !token.isEmpty {
            var allowed = CharacterSet.urlQueryAllowed
            allowed.remove(charactersIn: "&=+#")
            if let encoded = token.addingPercentEncoding(withAllowedCharacters: allowed) {
                components.percentEncodedFragment = "hub_token=\(encoded)"
            }
        }
        return components.url ?? URL(string: raw)
    }

    /// Fetch the miao.biz CNY wallet balance and auto-provisioned API key/models using the signed-in bearer token.
    public func fetchMiaoWallet(deviceName: String = "ios") async throws -> MiaoWalletSnapshot? {
        guard let walletOrigin = Self.walletOrigin(for: origin) else { return nil }
        let expected = generation
        let token = try await bearer()
        guard generation == expected else { throw HubAccountError.superseded }
        guard let endpoint = URL(string: walletOrigin.absoluteString + "/portal/api/client-key") else {
            throw HubAccountError.invalidEndpoint
        }
        var request = URLRequest(url: endpoint)
        request.httpMethod = "POST"
        request.setValue("Bearer " + token, forHTTPHeaderField: "Authorization")
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        request.setValue("application/json", forHTTPHeaderField: "Accept")
        let cleanDevice = deviceName.trimmingCharacters(in: .whitespacesAndNewlines)
        request.httpBody = try JSONEncoder().encode(WalletKeyRequest(deviceName: cleanDevice.isEmpty ? "ios" : cleanDevice))
        let (data, rawResponse) = try await session.data(for: request)
        guard generation == expected else { throw HubAccountError.superseded }
        guard let response = rawResponse as? HTTPURLResponse else { throw HubAccountError.malformed }
        guard (200..<300).contains(response.statusCode) else {
            if response.statusCode == 401 { throw HubAccountError.authenticationRequired }
            throw HubAccountError.rejected(response.statusCode)
        }
        guard data.count < 128 * 1024 else { throw HubAccountError.malformed }
        let decoded = try JSONDecoder().decode(WalletKeyResponse.self, from: data)
        guard let apiKey = decoded.apiKey, !apiKey.isEmpty else { throw HubAccountError.malformed }
        let baseURL = decoded.baseUrl?.trimmingCharacters(in: .whitespacesAndNewlines)
        let resolvedBase = (baseURL?.isEmpty == false) ? baseURL! : "https://miao.biz/v1"
        let displayName = decoded.displayName?.trimmingCharacters(in: .whitespacesAndNewlines)
        let resolvedName = (displayName?.isEmpty == false) ? displayName! : "miao.biz 钱包"
        let providerID = decoded.providerId?.trimmingCharacters(in: .whitespacesAndNewlines)
        let resolvedProvider = (providerID?.isEmpty == false) ? providerID! : "miao-cn"
        let apiType = decoded.apiType?.trimmingCharacters(in: .whitespacesAndNewlines)
        let resolvedApiType = (apiType?.isEmpty == false) ? apiType! : "openai"
        let topup = decoded.topupUrl?.trimmingCharacters(in: .whitespacesAndNewlines)
        let resolvedTopup = (topup?.isEmpty == false) ? topup! : "https://miao.biz/zh/account/topup/"
        let wallet = decoded.wallet
        let userName = wallet?.userName?.trimmingCharacters(in: .whitespacesAndNewlines)
        let currency = wallet?.currency?.trimmingCharacters(in: .whitespacesAndNewlines)
        return MiaoWalletSnapshot(
            providerID: resolvedProvider,
            displayName: resolvedName,
            baseURL: resolvedBase,
            apiType: resolvedApiType,
            apiKey: apiKey,
            models: (decoded.models ?? []).map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }.filter { !$0.isEmpty },
            userName: (userName?.isEmpty == false) ? userName! : "miao-user",
            currency: (currency?.isEmpty == false) ? currency! : "CNY",
            used: wallet?.used ?? 0,
            limit: wallet?.limit,
            topupURL: resolvedTopup
        )
    }

    public func bearer() async throws -> String {
        if let access, access.until > Date() { return access.value }
        guard let credential = login else { throw HubAccountError.authenticationRequired }
        let expected = generation
        do {
            let (data, _) = try await send("/api/auth/token", credential: credential)
            let token = try JSONDecoder().decode(Token.self, from: data).token
            guard generation == expected, login == credential else { throw HubAccountError.superseded }
            guard Self.validCredential(token), token.split(separator: ".").count == 3 else {
                throw HubAccountError.malformed
            }
            // Slide 30-day tokens forward daily when active, while still refreshing legacy 15-minute tokens at 10 minutes.
            access = (token, Self.accessDeadline(for: token))
            // An OAuth sign-in stores the access token itself as the credential,
            // so a rotated token must replace it or the next refresh uses a dead one.
            if login == credential, credential.split(separator: ".").count == 3 {
                login = token
                try? save(token)
            }
            return token
        } catch HubAccountError.authenticationRequired {
            if generation == expected { try clear() }
            throw HubAccountError.authenticationRequired
        }
    }

    public func syncChatHistory(
        since: Int64,
        groups: [HubChatGroupSync],
        sessions: [HubChatSessionSync]
    ) async throws -> HubChatSyncResult? {
        let expected = generation
        let token = try await bearer()
        guard generation == expected else { throw HubAccountError.superseded }
        let body = try JSONEncoder().encode(ChatSyncRequest(since: max(0, since), groups: groups, sessions: sessions))
        do {
            let (data, _) = try await send(
                "/api/hub/chat/sync",
                credential: token,
                body: body,
                retryable: true,
                maxResponseBytes: 8 * 1024 * 1024
            )
            guard generation == expected else { throw HubAccountError.superseded }
            return try JSONDecoder().decode(HubChatSyncResult.self, from: data)
        } catch HubAccountError.rejected(404) {
            return nil
        }
    }

    private struct ChatFilesExistsRequest: Encodable {
        let hashes: [String]
    }

    private struct ChatFilesExistsResponse: Decodable {
        let present: [String]
    }

    public func existingChatFiles(hashes: [String]) async throws -> Set<String> {
        let clean = Array(Set(hashes.map { $0.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() }.filter { $0.count == 64 })).prefix(200)
        guard !clean.isEmpty else { return [] }
        let expected = generation
        let token = try await bearer()
        guard generation == expected else { throw HubAccountError.superseded }
        let body = try JSONEncoder().encode(ChatFilesExistsRequest(hashes: Array(clean)))
        do {
            let (data, _) = try await send(
                "/api/hub/chat/files/exists",
                credential: token,
                body: body,
                retryable: true,
                maxResponseBytes: 128 * 1024
            )
            guard generation == expected else { throw HubAccountError.superseded }
            let decoded = try JSONDecoder().decode(ChatFilesExistsResponse.self, from: data)
            return Set(decoded.present.map { $0.lowercased() }.filter { $0.count == 64 })
        } catch HubAccountError.rejected(404) {
            return []
        }
    }

    public func uploadChatFile(sha256: String, name: String, mimeType: String, data: Data) async throws -> Bool {
        let cleanSha = sha256.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        guard cleanSha.count == 64, !data.isEmpty, data.count <= 25 * 1024 * 1024 else { return false }
        let expected = generation
        let token = try await bearer()
        guard generation == expected else { throw HubAccountError.superseded }
        let safeMime = mimeType.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ? "application/octet-stream" : mimeType
        do {
            _ = try await send(
                "/api/hub/chat/files/\(cleanSha)",
                credential: token,
                body: data,
                query: [
                    URLQueryItem(name: "name", value: String(name.prefix(200))),
                    URLQueryItem(name: "mime", value: safeMime),
                ],
                method: "PUT",
                retryable: true,
                maxResponseBytes: 64 * 1024,
                contentType: safeMime,
                useFileSession: true
            )
            return true
        } catch HubAccountError.rejected(let code) where code == 404 || code == 413 || code == 429 {
            return false
        }
    }

    public func downloadChatFile(sha256: String) async throws -> Data? {
        let cleanSha = sha256.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        guard cleanSha.count == 64 else { return nil }
        let expected = generation
        let token = try await bearer()
        guard generation == expected else { throw HubAccountError.superseded }
        do {
            let (data, _) = try await send(
                "/api/hub/chat/files/\(cleanSha)",
                credential: token,
                method: "GET",
                retryable: true,
                maxResponseBytes: 26 * 1024 * 1024,
                accept: "*/*",
                useFileSession: true
            )
            guard generation == expected else { throw HubAccountError.superseded }
            return data.isEmpty ? nil : data
        } catch HubAccountError.rejected(404) {
            return nil
        }
    }

    public func hosts() async throws -> [HubDirectoryHost] {
        let expected = generation
        let token = try await bearer()
        let (data, _) = try await send("/api/hub/hosts", credential: token)
        guard generation == expected else { throw HubAccountError.superseded }
        let hosts = try JSONDecoder().decode(Directory.self, from: data).data
        guard hosts.count <= 64, Set(hosts.map(\.id)).count == hosts.count,
              hosts.allSatisfy({ $0.hostID.range(of: "^[A-Za-z0-9_-]{16,128}$", options: .regularExpression) != nil
                && !$0.name.isEmpty && $0.name.utf8.count <= 512
                && $0.publicKey.utf8.count <= 128
                && (!$0.online || $0.runtimeID != nil) }) else { throw HubAccountError.malformed }
        for host in hosts {
            guard let key = try? decodeBase64URL(host.publicKey), key.count == 65,
                  (try? P256.Signing.PublicKey(x963Representation: key)) != nil else {
                throw HubAccountError.malformed
            }
            if let runtimeID = host.runtimeID {
                do { try RemoteTarget(hostID: host.hostID, runtimeID: runtimeID).validate() }
                catch { throw HubAccountError.malformed }
            }
        }
        cachedHosts = (expected, Date(), hosts)
        return hosts
    }

    public func cachedOrFreshHosts(maxAge: TimeInterval = 3.0) async throws -> [HubDirectoryHost] {
        if let cachedHosts, cachedHosts.generation == generation,
           Date().timeIntervalSince(cachedHosts.at) < maxAge {
            return cachedHosts.hosts
        }
        return try await hosts()
    }

    /// Account identity and non-secret display metadata come from authenticated
    /// session metadata, never JWT claims or an untrusted device request.
    public func authenticatedProfile() async throws -> HubAccountProfile {
        let expected = generation
        if login != nil, let verifiedProfile, verifiedProfile.generation == expected {
            return verifiedProfile.profile
        }
        _ = try await bearer()
        guard generation == expected, let credential = login else { throw HubAccountError.superseded }
        let (data, _) = try await send("/api/auth/get-session", credential: credential)
        guard generation == expected else { throw HubAccountError.superseded }
        guard let object = try JSONDecoder().decode(JSONValue.self, from: data).object,
              let user = object["user"]?.object,
              let id = user["id"]?.string,
              id.range(of: "^[A-Za-z0-9_-]{16,128}$", options: .regularExpression) != nil else {
            throw HubAccountError.authenticationRequired
        }
        let rawName = user["name"]?.string ?? user["login"]?.string ?? user["username"]?.string
        let name = rawName?.trimmingCharacters(in: .whitespacesAndNewlines)
        let rawEmail = user["email"]?.string?.trimmingCharacters(in: .whitespacesAndNewlines)
        let profile = HubAccountProfile(
            id: id,
            name: (name?.isEmpty == false) ? name : nil,
            email: (rawEmail?.isEmpty == false) ? rawEmail : nil
        )
        verifiedProfile = (expected, profile)
        return profile
    }

    /// Account identity comes from authenticated session metadata, not JWT claims or a device request.
    public func authenticatedAccountID() async throws -> String {
        try await authenticatedProfile().id
    }

    func enrollmentContext() async throws -> (generation: UInt64, accountID: String) {
        let expected = generation
        let id = try await authenticatedAccountID()
        try requireGeneration(expected)
        return (expected, id)
    }
    func requireGeneration(_ expected: UInt64) throws {
        guard generation == expected, login != nil else { throw HubAccountError.superseded }
    }

    public func roster() async throws -> SignedAccountRoster? {
        let expected = generation
        let accountID = try await authenticatedAccountID()
        let token = try await bearer()
        guard generation == expected else { throw HubAccountError.superseded }
        let (data, _) = try await send("/api/hub/roster", credential: token)
        guard generation == expected else { throw HubAccountError.superseded }
        return try SignedAccountRoster.hubRecord(data, accountID: accountID)
    }

    public func publishRoster(_ roster: SignedAccountRoster) async throws -> SignedAccountRoster {
        let expected = generation
        let accountID = try await authenticatedAccountID()
        guard roster.roster.accountID == accountID else { throw AccountRosterError.accountMismatch }
        let digest = try roster.fingerprint()
        let token = try await bearer()
        guard generation == expected else { throw HubAccountError.superseded }
        let body = try JSONEncoder().encode(RosterUpdate(sequence: roster.roster.sequence, payload: roster.roster,
                                                       signature: roster.signature, digest: digest))
        let (data, _) = try await send("/api/hub/roster", credential: token, body: body, method: "PUT")
        guard generation == expected else { throw HubAccountError.superseded }
        guard let published = try SignedAccountRoster.hubRecord(data, accountID: accountID),
              try published.fingerprint() == digest else { throw HubAccountError.malformed }
        return published
    }

    public func pushRegistrationAvailable(requireDelivery: Bool = false) async throws -> Bool {
        let expected = generation
        let token = try await bearer()
        let (data, _) = try await send("/api/hub/version", credential: token)
        guard generation == expected else { throw HubAccountError.superseded }
        let version = try JSONDecoder().decode(HubVersion.self, from: data)
        guard version.protocolVersion == 1, version.capabilities.count <= 32,
              version.capabilities.allSatisfy({ $0.utf8.count <= 128 }) else { throw HubAccountError.malformed }
        return version.capabilities.contains("push-registration") &&
            (!requireDelivery || version.capabilities.contains("push-delivery"))
    }

    public func registerPush(_ registration: PushDeviceRegistration) async throws -> HubPushRegistration {
        let expected = generation
        let token = try await bearer()
        let body = try JSONEncoder().encode(registration)
        let (data, _) = try await send("/api/hub/push/register", credential: token, body: body)
        guard generation == expected else { throw HubAccountError.superseded }
        let result = try JSONDecoder().decode(HubPushRegistration.self, from: data)
        guard result.registeredAt >= 0, UUID(uuidString: result.registrationID) != nil else {
            throw HubAccountError.malformed
        }
        return result
    }

    public func pushContext(deviceID: String, signalID: String) async throws -> HubPushNotice {
        guard deviceID.range(of: "^[A-Za-z0-9_-]{87}$", options: .regularExpression) != nil,
              signalID.range(of: "^[A-Za-z0-9_-]{16,128}$", options: .regularExpression) != nil else {
            throw HubAccountError.malformed
        }
        let expected = generation
        let token = try await bearer()
        let (data, _) = try await send("/api/hub/push/context", credential: token,
            query: [URLQueryItem(name: "deviceID", value: deviceID), URLQueryItem(name: "signalID", value: signalID)])
        guard generation == expected else { throw HubAccountError.superseded }
        guard data.count <= 8192 else { throw HubAccountError.malformed }
        let notice = try JSONDecoder().decode(HubPushNotice.self, from: data)
        guard notice.binding.deviceID == deviceID, notice.binding.signalID == signalID else {
            throw HubAccountError.malformed
        }
        return notice
    }

    public func revokeHost(_ hostID: String) async throws {
        guard hostID.range(of: "^[A-Za-z0-9_-]{16,128}$", options: .regularExpression) != nil else {
            throw HubAccountError.malformed
        }
        let expected = generation
        let token = try await bearer()
        let (data, _) = try await send("/api/hub/hosts/\(hostID)/revoke", credential: token, body: Data("{}".utf8))
        guard generation == expected else { throw HubAccountError.superseded }
        guard try JSONDecoder().decode(PushRevoked.self, from: data).revoked else { throw HubAccountError.malformed }
        cachedHosts = nil
    }

    public func revokePush(deviceID: String) async throws {
        guard let key = try? decodeBase64URL(deviceID), key.count == 65, key.base64URL == deviceID,
              (try? P256.Signing.PublicKey(x963Representation: key)) != nil else { throw HubAccountError.malformed }
        let expected = generation
        let token = try await bearer()
        let body = try JSONEncoder().encode(PushRevocation(deviceID: deviceID))
        let (data, _) = try await send("/api/hub/push/revoke", credential: token, body: body)
        guard generation == expected else { throw HubAccountError.superseded }
        guard try JSONDecoder().decode(PushRevoked.self, from: data).revoked else { throw HubAccountError.malformed }
    }

    public func signOut() async throws {
        let credential = login ?? pendingLogout
        try clear()
        pendingLogout = credential
        guard let credential else { return }
        // Local sign-out is immediate even when the network is unavailable; report failure to revoke remotely.
        do { _ = try await send("/api/auth/sign-out", credential: credential, body: Data("{}".utf8)) }
        catch HubAccountError.authenticationRequired {
            // An already expired/revoked session has no remaining server authority.
        }
        if pendingLogout == credential { pendingLogout = nil }
    }

    /// Clear locally persisted credentials immediately without blocking on a
    /// remote sign-out round trip (used before starting a fresh OAuth login).
    public func clearLocal() throws {
        pendingLogout = nil
        try clear()
    }

    public func close() {
        generation &+= 1
        login = nil
        pendingLogout = nil
        access = nil
        verifiedProfile = nil
        cachedHosts = nil
        relaySockets.forEach { $0.cancel(with: .policyViolation, reason: nil) }
        relaySockets.removeAll()
        session.invalidateAndCancel()
        fileSession.invalidateAndCancel()
        relaySession.invalidateAndCancel()
    }

    /// Directory discovery can update an execution instance, never the locally pinned host identity or device grant.
    func refreshedHost(_ host: ApprovedHost) async throws -> ApprovedHost {
        _ = try relayRequest(hubURL: host.hubURL, hostID: host.target.hostID, token: "validation")
        let directory = try await hosts()
        guard let current = directory.first(where: { $0.hostID == host.target.hostID && $0.runtimeID == host.target.runtimeID }), current.revokedAt == nil,
              current.publicKey == host.publicKey else { throw RemoteConnectionError.authorizationBlocked }
        guard current.online, let runtimeID = current.runtimeID else { throw RemoteRPCError.disconnected }
        return ApprovedHost(id: host.id, label: host.label, hubURL: host.hubURL,
                            target: RemoteTarget(hostID: host.target.hostID, runtimeID: runtimeID),
                            publicKey: host.publicKey, grantID: host.grantID, grantVersion: host.grantVersion)
    }

    /// The account owns the redirect-rejecting session so relay credentials cannot escape its origin.
    func relaySocket(hubURL: URL, hostID: String, runtimeID: String) async throws -> URLSessionWebSocketTask {
        // Validate before requesting a token, then fence sign-out during the token request.
        _ = try relayRequest(hubURL: hubURL, hostID: hostID, runtimeID: runtimeID, token: "validation")
        let expected = generation
        let token = try await bearer()
        guard expected == generation, login != nil else { throw HubAccountError.superseded }
        relaySockets.removeAll { $0.state == .completed || $0.state == .canceling }
        guard relaySockets.count < 64 else { throw RemoteRPCError.overloaded }
        let socket = relaySession.webSocketTask(with: try relayRequest(hubURL: hubURL, hostID: hostID, runtimeID: runtimeID, token: token))
        relaySockets.append(socket)
        return socket
    }

    func relayRequest(hubURL: URL, hostID: String, runtimeID: String? = nil, token: String) throws -> URLRequest {
        guard let supplied = URLComponents(url: hubURL, resolvingAgainstBaseURL: false),
              let canonical = URLComponents(url: origin, resolvingAgainstBaseURL: false),
              supplied.user == nil, supplied.password == nil, supplied.query == nil, supplied.fragment == nil,
              supplied.path.isEmpty || supplied.path == "/",
              supplied.scheme?.lowercased() == canonical.scheme,
              supplied.host?.lowercased() == canonical.host,
              (supplied.port ?? (canonical.scheme == "https" ? 443 : 80))
                == (canonical.port ?? (canonical.scheme == "https" ? 443 : 80)),
              Self.validCredential(token) else { throw HubAccountError.invalidEndpoint }
        try RemoteTarget(hostID: hostID, runtimeID: hostID).validate()
        let endpoint = try HubConnection.endpoint(hubURL: origin, hostID: hostID,
                                                  allowLoopbackHTTP: origin.scheme == "http", runtimeID: runtimeID)
        var request = URLRequest(url: endpoint)
        request.setValue("Bearer " + token, forHTTPHeaderField: "Authorization")
        request.cachePolicy = .reloadIgnoringLocalCacheData
        request.timeoutInterval = 30
        return request
    }

    private struct SignIn: Encodable { let email: String; let password: String }
    private struct SocialSignIn: Encodable { let provider: String; let callbackURL: String }
    private struct SocialStart: Decodable { let url: String }
    /// What the hub is told when a one-time code is traded for a session.
    ///
    /// `client` lets the hub file this sign-in under "phone app" instead of
    /// guessing from the User-Agent. The hub treats it as optional, but a
    /// native client that stays silent relies on its agent string, which is the
    /// sort of thing that changes without anyone noticing. Internal rather than
    /// private so a test can assert the wire shape.
    struct Exchange: Encodable {
        let code: String
        let client: String
    }
    private struct ExchangeResult: Decodable { let token: String }
    private struct Token: Decodable { let token: String }
    private struct ChatSyncRequest: Encodable {
        let since: Int64
        let groups: [HubChatGroupSync]
        let sessions: [HubChatSessionSync]
    }
    private struct RosterUpdate: Encodable { let sequence: Int64; let payload: AccountRosterPayload; let signature: String; let digest: String }
    private struct Directory: Decodable { let data: [HubDirectoryHost] }
    private struct HubVersion: Decodable {
        let protocolVersion: Int
        let capabilities: [String]
        enum CodingKeys: String, CodingKey { case protocolVersion = "protocol", capabilities }
    }
    private struct PushRevocation: Encodable { let deviceID: String }
    private struct PushRevoked: Decodable { let revoked: Bool }
    private struct PhoneSignIn: Encodable {
        let phone: String
        let password: String
        let client: String
    }
    private struct WalletKeyRequest: Encodable { let deviceName: String }
    private struct WalletKeyWallet: Decodable {
        let userName: String?
        let currency: String?
        let used: Double?
        let limit: Double?
    }
    private struct WalletKeyResponse: Decodable {
        let providerId: String?
        let displayName: String?
        let baseUrl: String?
        let apiType: String?
        let apiKey: String?
        let models: [String]?
        let topupUrl: String?
        let wallet: WalletKeyWallet?
    }

    private static func isTransientTransportError(_ error: Error) -> Bool {
        guard let urlError = error as? URLError else { return false }
        switch urlError.code {
        case .timedOut, .networkConnectionLost, .cannotConnectToHost,
             .cannotFindHost, .dnsLookupFailed, .secureConnectionFailed:
            return true
        default:
            return false
        }
    }

    private static func isTransientGatewayStatus(_ status: Int) -> Bool {
        status == 502 || status == 503 || status == 504 || (520...524).contains(status)
    }

    private func send(_ path: String, credential: String? = nil, body: Data? = nil,
                      query: [URLQueryItem] = [], method: String? = nil,
                      retryable: Bool = false, retryTransportOnly: Bool = false,
                      maxResponseBytes: Int = 128 * 1024,
                      contentType: String = "application/json",
                      accept: String = "application/json",
                      useFileSession: Bool = false) async throws -> (Data, HTTPURLResponse) {
        var components = URLComponents(url: origin.appendingPathComponent(String(path.dropFirst())), resolvingAgainstBaseURL: false)!
        if !query.isEmpty { components.queryItems = query }
        guard let url = components.url else { throw HubAccountError.invalidEndpoint }
        let resolvedMethod = method ?? (body == nil ? "GET" : "POST")
        var request = URLRequest(url: url)
        request.httpMethod = resolvedMethod
        request.httpBody = body
        request.setValue(origin.absoluteString, forHTTPHeaderField: "Origin")
        request.setValue(accept, forHTTPHeaderField: "Accept")
        if body != nil { request.setValue(contentType, forHTTPHeaderField: "Content-Type") }
        if let credential { request.setValue("Bearer " + credential, forHTTPHeaderField: "Authorization") }

        let canRetryHTTP = retryable || resolvedMethod == "GET"
        let canRetryTransport = canRetryHTTP || retryTransportOnly
        let maxAttempts = canRetryTransport ? 3 : 1
        let activeSession = useFileSession ? fileSession : session
        for attempt in 0..<maxAttempts {
            do {
                let (data, response) = try await activeSession.data(for: request)
                guard let response = response as? HTTPURLResponse else { throw HubAccountError.malformed }
                guard (200..<300).contains(response.statusCode) else {
                    if response.statusCode == 401 { throw HubAccountError.authenticationRequired }
                    if canRetryHTTP && attempt + 1 < maxAttempts && Self.isTransientGatewayStatus(response.statusCode) {
                        try await Task.sleep(for: .milliseconds(attempt == 0 ? 500 : 1200))
                        continue
                    }
                    throw HubAccountError.rejected(response.statusCode)
                }
                guard data.count <= maxResponseBytes else { throw HubAccountError.malformed }
                return (data, response)
            } catch {
                if canRetryTransport && attempt + 1 < maxAttempts && Self.isTransientTransportError(error) {
                    try await Task.sleep(for: .milliseconds(attempt == 0 ? 500 : 1200))
                    continue
                }
                throw error
            }
        }
        throw HubAccountError.malformed
    }

    private static func validCredential(_ value: String) -> Bool {
        !value.isEmpty && value.utf8.count <= 8192 && value.unicodeScalars.allSatisfy { (33...126).contains($0.value) }
    }

    private struct TokenExpiryClaims: Decodable { let exp: Double? }

    private static func accessDeadline(for token: String, now: Date = Date()) -> Date {
        let fallback = now.addingTimeInterval(600)
        let parts = token.split(separator: ".", omittingEmptySubsequences: false)
        guard parts.count == 3,
              let payload = try? decodeBase64URL(String(parts[1])),
              let exp = try? JSONDecoder().decode(TokenExpiryClaims.self, from: payload).exp else {
            return fallback
        }
        let margin = min(max((exp - now.timeIntervalSince1970) * 0.1, 300), 24 * 60 * 60)
        let refreshAt = exp - margin
        guard refreshAt > now.timeIntervalSince1970 + 60 else { return fallback }
        return Date(timeIntervalSince1970: min(refreshAt, now.timeIntervalSince1970 + 24 * 60 * 60))
    }

    private static func restoredAccessDeadline(for token: String, now: Date = Date()) -> Date? {
        let parts = token.split(separator: ".", omittingEmptySubsequences: false)
        guard parts.count == 3,
              let payload = try? decodeBase64URL(String(parts[1])),
              let exp = try? JSONDecoder().decode(TokenExpiryClaims.self, from: payload).exp else {
            return nil
        }
        let remaining = exp - now.timeIntervalSince1970
        // Reuse a long-lived JWT immediately on cold start so connecting skips
        // an extra token round trip, while still sliding expiry forward shortly after.
        guard remaining > 24 * 60 * 60 else { return nil }
        if remaining > 29 * 24 * 60 * 60 { return accessDeadline(for: token, now: now) }
        return now.addingTimeInterval(30)
    }

    private var keychainQuery: [String: Any] {
        [kSecClass as String: kSecClassGenericPassword,
         kSecAttrService as String: keychainService,
         kSecAttrAccount as String: origin.absoluteString,
         kSecAttrSynchronizable as String: false]
    }

    private func save(_ credential: String) throws {
        let data = Data(credential.utf8)
        let status = SecItemUpdate(keychainQuery as CFDictionary, [kSecValueData as String: data] as CFDictionary)
        if status == errSecSuccess { return }
        guard status == errSecItemNotFound else { throw HubAccountError.storage(status) }
        var entry = keychainQuery
        entry[kSecValueData as String] = data
        entry[kSecAttrAccessible as String] = kSecAttrAccessibleWhenUnlockedThisDeviceOnly
        let added = SecItemAdd(entry as CFDictionary, nil)
        guard added == errSecSuccess else { throw HubAccountError.storage(added) }
    }

    private func clear() throws {
        relaySockets.forEach { $0.cancel(with: .policyViolation, reason: nil) }
        relaySockets.removeAll()
        generation &+= 1
        login = nil
        access = nil
        verifiedProfile = nil
        cachedHosts = nil
        let status = SecItemDelete(keychainQuery as CFDictionary)
        guard status == errSecSuccess || status == errSecItemNotFound else { throw HubAccountError.storage(status) }
    }
}

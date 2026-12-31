import Foundation
import SwiftUI
import Observation
import CryptoKit
import MiaoCore
import UIKit
import AuthenticationServices
import UniformTypeIdentifiers
import UserNotifications

@MainActor @Observable
final class AppModel {
    let identity = DeviceIdentity(service: AppTestConfiguration.runID.map { "miao.remote.ui-test." + $0 } ?? "miao.remote.device")
    let directory = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
        .appendingPathComponent(AppTestConfiguration.runID.map { "MiaoRemoteUITest-" + $0 } ?? "MiaoRemote")
    var hosts: [AuthorizedHost] = []
    var attempts: [PairingAttempt] = []
    var clients: [UUID: HostClient] = [:]
    var error: String?
    var pairing: String?
    var fingerprint: String?
    var accountURL = ""
    /// Build-time default relay origin (`MIAO_HUB_ORIGIN`), falling back to the
    /// shipped Hub so an account there needs no local configuration. The login
    /// field stays empty for it; typing another origin selects that Hub instead.
    var defaultAccountURL: String {
        let configured = (Bundle.main.object(forInfoDictionaryKey: "MiaoHubOrigin") as? String) ?? ""
        return configured.isEmpty ? "https://hub.mtty.dev" : configured
    }
    var accountSignedIn = false
    var accountBusy = false
    var directoryRefreshing = false
    var accountProfile: HubAccountProfile?
    var walletSnapshot: MiaoWalletSnapshot?
    var walletBusy = false
    var walletError: String?
    var revocationPending = false
    var accountError: String?
    var discoveredHosts: [HubDirectoryHost] = []

    var isMiaoBizAccount: Bool {
        let host = accountOrigin?.host ?? URL(string: accountURL)?.host ?? ""
        return host.lowercased().contains("miao.biz")
    }
    var connectionEpoch = 0
    var notificationsBusy = false
    var notificationsRegistered = false
    var notificationsError: String?
    var notificationsWanted = false
    var notificationsRevocationPending = false
    var notificationHostID: UUID?
    var notificationDestination: NotificationDestination?
    var notificationOpening = false
    /// Local-only quieting: the phone stops counting this Session in its badge
    /// and list attention, while the host's own push policy remains untouched.
    var mutedSessions: Set<String> = Set(UserDefaults.standard.stringArray(forKey: "miao.mutedSessions") ?? [])
    private var notificationOpenTask: Task<Void, Never>?
    private var notificationEpoch = 0
    private var pushTask: Task<Void, Never>?
    var enrollmentRequest = ""
    var enrollmentIncoming = ""
    var enrollmentResponse = ""
    var enrollmentApproved = ""
    var enrollmentPin = ""
    var enrollmentSigner = ""
    var enrollmentSignerConsent = false
    var enrollmentIndependentPin = false
    var enrollmentBusy = false
    var enrollmentError: String?
    var enrollmentComplete = false
    private var enrollment: AccountEnrollment?
    private var enrollmentStore: AccountEnrollmentStore?
    private var account: HubAccount?
    private var accountOrigin: URL?
    private var accountLoaded = false
    private var accountEpoch = 0
    private var loadTask: Task<Void, Never>?
    private var registry: HostRegistry?
    private var pairTask: Task<Void, Never>?
    private var scenes: [UUID: ScenePhase] = [:]
    private var reloadEpoch = 0
    @ObservationIgnored private var pendingWalletRefreshOnForeground = false
    @ObservationIgnored private var lastWalletSyncAt: CFAbsoluteTime = 0

    init() {
        NotificationCenter.default.addObserver(
            forName: UIApplication.willEnterForegroundNotification,
            object: nil,
            queue: .main
        ) { [weak self] _ in
            Task { @MainActor [weak self] in
                self?.handleWillEnterForegroundForWallet()
            }
        }
    }

    private func handleWillEnterForegroundForWallet() {
        guard accountSignedIn, isMiaoBizAccount else { return }
        let shouldForce = pendingWalletRefreshOnForeground
        pendingWalletRefreshOnForeground = false
        guard shouldForce || (CFAbsoluteTimeGetCurrent() - lastWalletSyncAt >= 60) else { return }
        Task { await syncMiaoWallet() }
    }

    private var notificationPreference: String {
        AppTestConfiguration.runID.map { "miao.remote.ui-test-notifications." + $0 } ?? "miao.remote.notifications"
    }

    func openNotification(_ signalID: String) {
        notificationOpenTask?.cancel()
        notificationDestination = nil
        notificationOpening = true
        notificationOpenTask = Task {
            defer { if !Task.isCancelled { notificationOpening = false } }
            await load()
            guard !Task.isCancelled, accountSignedIn, let account else { return }
            let epoch = accountEpoch
            do {
                let key = try await identity.loadOrCreate()
                let notice = try await account.pushContext(deviceID: publicKey(key), signalID: signalID)
                let origin = await account.origin
                guard !Task.isCancelled, accountEpoch == epoch, accountSignedIn,
                      let record = hosts.first(where: { $0.host.target.hostID == notice.binding.hostID && $0.host.hubURL == origin }),
                      let client = clients[record.id] else { throw HubAccountError.authenticationRequired }
                let payload = try notice.resolve(device: key, host: record)
                notificationHostID = record.id
                let until = Date().addingTimeInterval(15)
                while !client.ready && Date() < until {
                    try Task.checkCancellation()
                    guard accountEpoch == epoch, accountSignedIn, hosts.contains(where: { $0.id == record.id }) else {
                        throw HubAccountError.superseded
                    }
                    try await Task.sleep(for: .milliseconds(100))
                }
                guard client.ready, client.runtimeID == notice.binding.runtimeID else { throw HubAccountError.superseded }
                let result = try await client.request(.sessionGet, sessionID: payload.sessionID)
                guard !Task.isCancelled, accountEpoch == epoch, accountSignedIn,
                      let summary = SessionSummary(result), summary.id == payload.sessionID,
                      summary.projectID == payload.projectID, payload.expiresAt > Int64(Date().timeIntervalSince1970 * 1000),
                      hosts.contains(where: { $0.id == record.id }) else { throw HubAccountError.superseded }
                notificationDestination = NotificationDestination(hostID: record.id, summary: summary)
            } catch {
                if !Task.isCancelled && accountEpoch == epoch { notificationsError = "无法打开此通知，请从电脑列表查看当前会话" }
            }
        }
    }

    func enableNotifications() async {
        guard !notificationsBusy, !notificationsRevocationPending, accountSignedIn, let account else { return }
        notificationsBusy = true; notificationsError = nil
        let epoch = accountEpoch
        defer { notificationsBusy = false }
        do {
            guard let raw = Bundle.main.object(forInfoDictionaryKey: "MiaoPushEnvironment") as? String,
                  PushEnvironment(rawValue: raw) != nil,
                  try await account.pushRegistrationAvailable(requireDelivery: true) else {
                notificationsError = "此连接暂不支持通知"; return
            }
            guard epoch == accountEpoch, accountSignedIn else { return }
            let allowed = try await UNUserNotificationCenter.current().requestAuthorization(options: [.alert, .sound, .badge])
            guard epoch == accountEpoch, accountSignedIn else { return }
            guard allowed else { notificationsError = "请在系统设置中允许 miao 通知"; return }
            notificationsWanted = true
            UserDefaults.standard.set(true, forKey: notificationPreference)
            UIApplication.shared.registerForRemoteNotifications()
        } catch { if epoch == accountEpoch { notificationsError = "通知连接未完成，请重试" } }
    }

    func disableNotifications() async {
        guard !notificationsBusy else { return }
        notificationsBusy = true
        notificationsWanted = false; notificationsRegistered = false; notificationEpoch += 1
        UserDefaults.standard.set(false, forKey: notificationPreference)
        UIApplication.shared.unregisterForRemoteNotifications()
        AppNotifications.shared.forget()
        try? await UNUserNotificationCenter.current().setBadgeCount(0)
        let epoch = accountEpoch
        await pushTask?.value
        defer { notificationsBusy = false }
        guard epoch == accountEpoch else { return }
        do {
            if accountSignedIn, let account {
                let key = try await identity.loadOrCreate()
                try await account.revokePush(deviceID: publicKey(key))
            }
            guard epoch == accountEpoch else { return }
            notificationsRevocationPending = false; notificationsError = nil
            UserDefaults.standard.set(false, forKey: notificationPreference + ".revoke")
        } catch {
            guard epoch == accountEpoch else { return }
            notificationsRevocationPending = true
            UserDefaults.standard.set(true, forKey: notificationPreference + ".revoke")
            notificationsError = "通知已在本机关闭，中继注销未确认，请重试"
        }
    }

    func receivePushToken(_ token: Data) {
        guard notificationsWanted, accountSignedIn, let account,
              let raw = Bundle.main.object(forInfoDictionaryKey: "MiaoPushEnvironment") as? String,
              let environment = PushEnvironment(rawValue: raw) else { return }
        notificationEpoch += 1
        let generation = notificationEpoch
        let epoch = accountEpoch
        let previous = pushTask
        pushTask = Task {
            await previous?.value
            guard generation == notificationEpoch, epoch == accountEpoch, notificationsWanted, accountSignedIn else { return }
            do {
                let key = try await identity.loadOrCreate()
                let registration = try PushDeviceRegistration(deviceID: publicKey(key), token: token, environment: environment)
                guard try await account.pushRegistrationAvailable(requireDelivery: true) else {
                    throw HubAccountError.rejected(503)
                }
                _ = try await account.registerPush(registration)
                guard generation == notificationEpoch, epoch == accountEpoch, notificationsWanted, accountSignedIn else { return }
                notificationsRegistered = true; notificationsError = nil
            } catch {
                guard generation == notificationEpoch, epoch == accountEpoch else { return }
                notificationsRegistered = false; notificationsError = "通知连接未完成，请重试"
            }
        }
    }

    func pushRegistrationFailed() {
        notificationEpoch += 1
        notificationsRegistered = false
        if notificationsWanted { notificationsError = "通知暂不可用，请稍后重试" }
    }

    /// The icon badge is the only attention signal that survives the app being
    /// closed, so it follows the same aggregate the inbox shows.
    var totalPending: Int {
        clients.values.reduce(0) { total, client in
            total + client.inbox.reduce(0) { sum, entry in
                mutedSessions.contains(entry.sessionID) ? sum : sum + entry.count
            }
        }
    }

    func isMuted(_ sessionID: String) -> Bool { mutedSessions.contains(sessionID) }

    func toggleMute(_ sessionID: String) async {
        if mutedSessions.contains(sessionID) { mutedSessions.remove(sessionID) }
        else { mutedSessions.insert(sessionID) }
        UserDefaults.standard.set(Array(mutedSessions), forKey: "miao.mutedSessions")
        await refreshBadge()
    }

    func refreshBadge() async {
        guard notificationsWanted else { return }
        try? await UNUserNotificationCenter.current().setBadgeCount(totalPending)
    }

    private func restoreNotifications() async {
        notificationsWanted = UserDefaults.standard.bool(forKey: notificationPreference)
        notificationsRevocationPending = UserDefaults.standard.bool(forKey: notificationPreference + ".revoke")
        if notificationsRevocationPending { await disableNotifications(); return }
        guard notificationsWanted, accountSignedIn,
              let raw = Bundle.main.object(forInfoDictionaryKey: "MiaoPushEnvironment") as? String,
              PushEnvironment(rawValue: raw) != nil else { return }
        let epoch = accountEpoch
        let settings = await UNUserNotificationCenter.current().notificationSettings()
        guard epoch == accountEpoch, accountSignedIn, notificationsWanted else { return }
        if settings.authorizationStatus == .authorized || settings.authorizationStatus == .provisional {
            UIApplication.shared.registerForRemoteNotifications()
        } else if settings.authorizationStatus == .denied {
            await disableNotifications()
            if !notificationsRevocationPending { notificationsError = "请在系统设置中允许 miao 通知" }
        } else { notificationsRegistered = false }
    }

    func load() async {
        if let loadTask { await loadTask.value; return }
        let task = Task { await initialize() }
        loadTask = task
        await task.value
        loadTask = nil
    }

    /// Last verified signed-in account identity. `authenticatedAccountID()`
    /// performs a network round trip, so visibility must not depend on it
    /// succeeding on every reload; a transient failure would otherwise hide
    /// every account host while the UI still reports 已登录.
    private var accountIdentityID: String?

    private func initialize() async {
        do {
            let key = try await identity.loadOrCreate()
            if registry == nil { registry = try HostRegistry(directory: directory, deviceKey: publicKey(key), allowLoopbackHTTP: AppTestConfiguration.allowLoopbackHTTP) }
            if enrollmentStore == nil { enrollmentStore = try AccountEnrollmentStore(directory: directory, deviceKey: publicKey(key), allowLoopbackHTTP: AppTestConfiguration.allowLoopbackHTTP) }
            var restored = false
            if !accountLoaded {
                accountLoaded = true
                restored = true
                await restoreAccount()
            }
            try await reload()
            if accountSignedIn, !restored { await refreshDirectory() }
            await restoreNotifications()
        } catch { self.error = userMessage(error) }
    }

    private func reload() async throws {
        guard let registry else { return }
        reloadEpoch += 1
        let generation = reloadEpoch
        let snapshot = try await registry.snapshot()
        let signedInAccount = accountSignedIn ? accountIdentityID : nil
        let visible = snapshot.hosts.filter { $0.accountID == signedInAccount && $0.accountID != nil }
            + snapshot.hosts.filter { $0.accountID == nil }
        guard generation == reloadEpoch else { return }
        for (id, client) in clients {
            if !visible.contains(where: {
                $0 == client.record || ($0.accountID != nil && $0.accountID == client.record.accountID && $0.host == client.record.host)
            }) { await client.close(); clients[id] = nil }
        }
        hosts = visible
        attempts = snapshot.attempts
        for record in hosts where clients[record.id] == nil {
            let client = try HostClient(record: record, identity: identity, directory: directory.appendingPathComponent("checkpoints"), account: accountFor(record.host.hubURL), registry: registry)
            clients[record.id] = client
            if record.accountID != nil {
                for (id, phase) in scenes { await client.scene(id, phase: phase) }
            }
        }
    }

    /// One tap connects account computers: enrolled devices use accepted trust, and
    /// fresh devices request the computer's same-account auto-admission (owner toggle).
    func connectAccountDevices() async {
        guard !accountBusy, !enrollmentBusy, accountSignedIn, let account, let registry else { return }
        accountBusy = true; accountError = nil
        let epoch = accountEpoch
        defer { accountBusy = false }
        do {
            let directory = try await account.hosts()
            guard epoch == accountEpoch, accountSignedIn else { throw HubAccountError.superseded }
            let accountID = try await account.authenticatedAccountID()
            let origin = await account.origin
            try await registry.restoreAccountHosts(hubURL: origin, accountID: accountID)
            try await admitSignedInHosts(directory, account: account, epoch: epoch)
            guard epoch == accountEpoch, accountSignedIn else { return }
            await refreshDirectory()
        } catch { if epoch == accountEpoch { accountError = accountMessage(error) } }
    }

    func pair(_ uri: String, label: String) {
        guard pairTask == nil, let registry else { return }
        let invitation: PairingInvitation
        do { invitation = try PairingInvitation.parse(uri, allowLoopbackHTTP: AppTestConfiguration.allowLoopbackHTTP) }
        catch { self.error = userMessage(error); return }
        guard accountSignedIn || AppTestConfiguration.allowLegacyTransport else {
            error = "请先登录电脑使用的中继，再扫码配对"; return
        }
        error = nil; fingerprint = nil; pairing = "正在连接电脑…"
        pairTask = Task {
            do {
                try await registry.begin(invitation)
                let paired = try await HubConnection.pair(invitation: invitation, identity: identity.loadOrCreate(),
                    label: label,
                    allowLoopbackHTTP: AppTestConfiguration.allowLoopbackHTTP, account: account,
                    pending: { [weak self] value in await self?.pending(value) },
                    persist: { host, grant in try await registry.approve(host: host, grant: grant, pairingID: invitation.pairingID) },
                    reconcile: { _ in throw RemoteRPCError.disconnected })
                // The shared scene coordinator owns normal connections, not this temporary pairing sheet.
                await paired.connection.close()
                try await reload()
                pairing = nil; fingerprint = nil
            } catch is CancellationError { pairing = nil }
            catch { self.error = userMessage(error); pairing = nil; try? await reload() }
            pairTask = nil
        }
    }

    private var accountPreference: String { AppTestConfiguration.runID.map { "miao.remote.ui-test-origin." + $0 } ?? "miao.remote.hub-origin" }
    private var accountProfilePreference: String { AppTestConfiguration.runID.map { "miao.remote.ui-test-profile." + $0 } ?? "miao.remote.hub-profile" }
    private var accountService: String { AppTestConfiguration.runID.map { "miao.remote.ui-test-account." + $0 } ?? "miao.remote.hub-account" }

    private func persistAccountProfile(_ profile: HubAccountProfile?) {
        accountProfile = profile
        accountIdentityID = profile?.id
        if let profile, let data = try? JSONEncoder().encode(profile) {
            UserDefaults.standard.set(data, forKey: accountProfilePreference)
        } else {
            UserDefaults.standard.removeObject(forKey: accountProfilePreference)
        }
    }

    private func loadPersistedAccountProfile() -> HubAccountProfile? {
        guard let data = UserDefaults.standard.data(forKey: accountProfilePreference) else { return nil }
        return try? JSONDecoder().decode(HubAccountProfile.self, from: data)
    }

    private func accountFor(_ url: URL) -> HubAccount? {
        guard accountSignedIn, let accountOrigin,
              let left = URLComponents(url: url, resolvingAgainstBaseURL: false),
              let right = URLComponents(url: accountOrigin, resolvingAgainstBaseURL: false),
              left.scheme?.lowercased() == right.scheme?.lowercased(),
              left.host?.lowercased() == right.host?.lowercased(),
              (left.port ?? (left.scheme?.lowercased() == "https" ? 443 : 80))
                == (right.port ?? (right.scheme == "https" ? 443 : 80)) else { return nil }
        return account
    }

    private func restoreAccount() async {
        guard let saved = UserDefaults.standard.string(forKey: accountPreference), let url = URL(string: saved) else { return }
        accountURL = saved
        accountBusy = true
        defer { accountBusy = false }
        do {
            let restored = try HubAccount(origin: url, keychainService: accountService, allowLoopbackHTTP: AppTestConfiguration.allowLoopbackHTTP)
            account = restored; accountOrigin = await restored.origin
            accountSignedIn = try await restored.restore()
            if accountSignedIn {
                if let cached = loadPersistedAccountProfile() {
                    accountProfile = cached
                    accountIdentityID = cached.id
                }
                await refreshDirectory()
                await syncMiaoWallet()
            }
        } catch { accountError = "中继登录未恢复，请重新登录" }
    }

    func signIn(origin: String, email: String, password: String) async {
        guard !accountBusy else { return }
        accountBusy = true; accountError = nil
        walletBusy = false
        accountEpoch += 1
        let generation = accountEpoch
        defer { if generation == accountEpoch { accountBusy = false } }
        do {
            // An empty origin means the shipped default Hub.
            let raw = origin.trimmingCharacters(in: .whitespacesAndNewlines)
            let resolved = raw.isEmpty ? defaultAccountURL : raw
            guard let url = URL(string: resolved) else { throw HubAccountError.invalidEndpoint }
            let next = try HubAccount(origin: url, keychainService: accountService, allowLoopbackHTTP: AppTestConfiguration.allowLoopbackHTTP)
            persistAccountProfile(nil)
            accountSignedIn = false; discoveredHosts = []
            await clearEnrollment()
            let pendingPair = pairTask
            pendingPair?.cancel(); await pendingPair?.value
            for client in clients.values { await client.close() }
            clients.removeAll()
            if let account { try await account.signOut(); await account.close() }
            // Restore only to revoke this device's previous stored session before replacing it.
            if try await next.restore() { try await next.signOut() }
            try await next.signIn(email: email.trimmingCharacters(in: .whitespacesAndNewlines), password: password)
            guard generation == accountEpoch else { try? await next.signOut(); await next.close(); return }
            let canonical = await next.origin
            account = next; accountOrigin = canonical
            accountURL = canonical.absoluteString
            accountSignedIn = true; revocationPending = false
            UserDefaults.standard.set(accountURL, forKey: accountPreference)
            try await reload()
            connectionEpoch += 1
            await refreshDirectory()
            await syncMiaoWallet()
            await restoreNotifications()
        } catch {
            if generation == accountEpoch {
                accountError = accountMessage(error)
                try? await reload()
                connectionEpoch += 1
            }
        }
    }

    /// Sign in with phone number and password (for `hub.miao.biz` accounts).
    func signInWithPhone(origin: String = "https://hub.miao.biz", phone: String, password: String) async {
        guard !accountBusy else { return }
        accountBusy = true; accountError = nil
        walletBusy = false
        accountEpoch += 1
        let generation = accountEpoch
        defer { if generation == accountEpoch { accountBusy = false } }
        do {
            let raw = origin.trimmingCharacters(in: .whitespacesAndNewlines)
            let resolved = raw.isEmpty ? "https://hub.miao.biz" : raw
            guard let url = URL(string: resolved) else { throw HubAccountError.invalidEndpoint }
            let next = try HubAccount(origin: url, keychainService: accountService, allowLoopbackHTTP: AppTestConfiguration.allowLoopbackHTTP)
            persistAccountProfile(nil)
            walletSnapshot = nil; walletError = nil
            accountSignedIn = false; discoveredHosts = []
            await clearEnrollment()
            let pendingPair = pairTask
            pendingPair?.cancel(); await pendingPair?.value
            for client in clients.values { await client.close() }
            clients.removeAll()
            if let previous = account {
                account = nil
                await previous.close()
            }
            try? await next.clearLocal()
            try await next.signInWithPhone(phone: phone, password: password)
            guard generation == accountEpoch else { try? await next.signOut(); await next.close(); return }
            let canonical = await next.origin
            account = next; accountOrigin = canonical
            accountURL = canonical.absoluteString
            accountSignedIn = true; revocationPending = false
            UserDefaults.standard.set(accountURL, forKey: accountPreference)
            try await reload()
            connectionEpoch += 1
            await refreshDirectory()
            await syncMiaoWallet()
            await restoreNotifications()
        } catch {
            if generation == accountEpoch {
                accountError = accountMessage(error)
                try? await reload()
                connectionEpoch += 1
            }
        }
    }

    func currentAccountSyncKey() async -> String? {
        guard accountSignedIn, let account else { return nil }
        let origin = (await account.origin).absoluteString.lowercased()
        if let id = accountIdentityID ?? accountProfile?.id, !id.isEmpty {
            return "\(origin)|\(id)"
        }
        guard let profile = try? await account.authenticatedProfile() else { return nil }
        persistAccountProfile(profile)
        return "\(origin)|\(profile.id)"
    }

    func syncChatHistory(
        since: Int64,
        groups: [HubChatGroupSync],
        sessions: [HubChatSessionSync]
    ) async throws -> HubChatSyncResult? {
        guard accountSignedIn, let account else { return nil }
        return try await account.syncChatHistory(since: since, groups: groups, sessions: sessions)
    }

    func existingChatFiles(hashes: [String]) async throws -> Set<String> {
        guard accountSignedIn, let account else { return [] }
        return try await account.existingChatFiles(hashes: hashes)
    }

    func uploadChatFile(sha256: String, name: String, mimeType: String, data: Data) async throws -> Bool {
        guard accountSignedIn, let account else { return false }
        return try await account.uploadChatFile(sha256: sha256, name: name, mimeType: mimeType, data: data)
    }

    func downloadChatFile(sha256: String) async throws -> Data? {
        guard accountSignedIn, let account else { return nil }
        return try await account.downloadChatFile(sha256: sha256)
    }

    func syncMiaoWallet() async {
        guard !walletBusy else { return }
        guard accountSignedIn, let account else {
            walletSnapshot = nil
            walletError = nil
            return
        }
        let origin = await account.origin
        guard HubAccount.walletOrigin(for: origin) != nil else {
            walletSnapshot = nil
            walletError = nil
            return
        }
        walletBusy = true
        walletError = nil
        let generation = accountEpoch
        defer { if generation == accountEpoch { walletBusy = false } }
        do {
            let snap = try await account.fetchMiaoWallet(deviceName: UIDevice.current.name)
            guard generation == accountEpoch, accountSignedIn else { return }
            walletSnapshot = snap
            walletError = nil
            lastWalletSyncAt = CFAbsoluteTimeGetCurrent()
        } catch {
            guard generation == accountEpoch else { return }
            walletError = "钱包余额同步失败，请稍后重试"
        }
    }

    /// Resolves the web top-up URL synced with the active `miao.biz` account and
    /// schedules an automatic wallet balance refresh when returning to the app.
    func authorizedTopupURL(customURL: String? = nil) async -> URL? {
        pendingWalletRefreshOnForeground = true
        let base = customURL ?? walletSnapshot?.topupURL
        if let account, accountSignedIn {
            return await account.authorizedTopupURL(baseTopupURL: base)
        }
        let fallback = (base?.isEmpty == false) ? base! : "https://miao.biz/zh/account/topup/"
        return URL(string: fallback)
    }

    /// Sign in through the Hub's advertised OAuth provider. The
    /// browser returns to the app's own scheme with a one-time code.
    func signInWithOAuth(provider: String) async {
        guard !accountBusy else { return }
        accountBusy = true; accountError = nil
        walletBusy = false
        accountEpoch += 1
        let generation = accountEpoch
        defer { if generation == accountEpoch { accountBusy = false } }
        do {
            let raw = (accountURL.isEmpty ? defaultAccountURL : accountURL).trimmingCharacters(in: .whitespacesAndNewlines)
            guard let url = URL(string: raw) else { throw HubAccountError.invalidEndpoint }
            let next = try HubAccount(origin: url, keychainService: accountService, allowLoopbackHTTP: AppTestConfiguration.allowLoopbackHTTP)
            persistAccountProfile(nil)
            accountSignedIn = false; discoveredHosts = []
            await clearEnrollment()
            let pendingPair = pairTask
            pendingPair?.cancel(); await pendingPair?.value
            for client in clients.values { await client.close() }
            clients.removeAll()
            if let previous = account {
                account = nil
                await previous.close()
            }
            try? await next.clearLocal()
            let authorize = try await next.oauthAuthorizeURL(provider: provider, callbackURL: "miao://auth")
            let code = try await Self.presentOAuth(url: authorize, scheme: "miao")
            try await next.signInWithOAuth(code: code)
            guard generation == accountEpoch else { try? await next.signOut(); await next.close(); return }
            let canonical = await next.origin
            account = next; accountOrigin = canonical
            accountURL = canonical.absoluteString
            accountSignedIn = true; revocationPending = false
            UserDefaults.standard.set(accountURL, forKey: accountPreference)
            try await reload()
            connectionEpoch += 1
            await refreshDirectory()
            await syncMiaoWallet()
            await restoreNotifications()
        } catch {
            if generation == accountEpoch {
                if let authError = error as? ASWebAuthenticationSessionError, authError.code == .canceledLogin {
                    accountError = nil
                } else {
                    accountError = accountMessage(error)
                }
                try? await reload()
                connectionEpoch += 1
            }
        }
    }

    private static func presentOAuth(url: URL, scheme: String) async throws -> String {
        try await withCheckedThrowingContinuation { continuation in
            let anchor = OAuthPresentationAnchor.shared
            let session = ASWebAuthenticationSession(url: url, callbackURLScheme: scheme) { callback, error in
                Task { @MainActor in anchor.activeSession = nil }
                if let error { continuation.resume(throwing: error); return }
                guard let callback,
                      let components = URLComponents(url: callback, resolvingAgainstBaseURL: false) else {
                    continuation.resume(throwing: HubAccountError.malformed); return
                }
                if components.queryItems?.first(where: { $0.name == "error" }) != nil {
                    continuation.resume(throwing: HubAccountError.authenticationRequired); return
                }
                guard let code = components.queryItems?.first(where: { $0.name == "code" })?.value, !code.isEmpty else {
                    continuation.resume(throwing: HubAccountError.malformed); return
                }
                continuation.resume(returning: code)
            }
            session.presentationContextProvider = anchor
            session.prefersEphemeralWebBrowserSession = false
            anchor.activeSession = session
            if !session.start() {
                anchor.activeSession = nil
                continuation.resume(throwing: HubAccountError.authenticationRequired)
            }
        }
    }

    func signOut() async {
        guard !accountBusy else { return }
        accountBusy = true; walletBusy = false; accountEpoch += 1
        notificationOpenTask?.cancel()
        notificationHostID = nil; notificationDestination = nil; notificationOpening = false
        persistAccountProfile(nil)
        walletSnapshot = nil; walletError = nil
        accountSignedIn = false; discoveredHosts = []
        await clearEnrollment()
        notificationEpoch += 1; notificationsRegistered = false
        UIApplication.shared.unregisterForRemoteNotifications()
        AppNotifications.shared.forget()
        try? await UNUserNotificationCenter.current().setBadgeCount(0)
        await pushTask?.value
        let pendingPair = pairTask
        pendingPair?.cancel(); await pendingPair?.value
        for client in clients.values { await client.close() }
        clients.removeAll()
        do { try await account?.signOut(); accountError = nil; revocationPending = false }
        catch { revocationPending = true; accountError = "已从本机退出。中继撤销未确认，请联网后再次退出登录" }
        // Keep the account actor to allow an explicit retry of uncertain remote revocation.
        try? await reload()
        connectionEpoch += 1
        accountBusy = false
    }

    func refreshDirectory() async {
        guard !directoryRefreshing else { return }
        guard accountSignedIn, let account else { return }
        directoryRefreshing = true
        defer { directoryRefreshing = false }
        accountError = nil
        let generation = accountEpoch
        do {
            if let profile = try? await account.authenticatedProfile(),
               generation == accountEpoch, accountSignedIn {
                persistAccountProfile(profile)
            }
            let hosts = try await account.hosts()
            guard generation == accountEpoch, accountSignedIn else { return }
            discoveredHosts = hosts
            if let registry {
                let origin = await account.origin
                try? await registry.rename(hosts, hubURL: origin)
                try await reload()
            }
            try await admitSignedInHosts(hosts, account: account, epoch: generation)
            guard generation == accountEpoch, accountSignedIn else { return }
            discoveredHosts = hosts
        } catch {
            guard generation == accountEpoch else { return }
            accountError = accountMessage(error)
            if error as? HubAccountError == .authenticationRequired {
                persistAccountProfile(nil)
                walletSnapshot = nil; walletError = nil
                accountSignedIn = false; discoveredHosts = []
                for client in clients.values { await client.close() }
                connectionEpoch += 1
            }
        }
    }

    /// Explicit user-triggered refresh from the sidebar or account page: avoids
    /// racing with `scene(_:phase:)`'s detached refresh, restores hidden account
    /// hosts, refreshes directory/profile, and immediately reconnects any offline
    /// or stuck clients without waiting for exponential backoff.
    func manualRefreshRemote(sceneID: UUID) async {
        guard accountSignedIn, let account else { return }
        scenes[sceneID] = .active
        if let registry {
            if let profile = try? await account.authenticatedProfile() {
                persistAccountProfile(profile)
                let origin = await account.origin
                try? await registry.restoreAccountHosts(hubURL: origin, accountID: profile.id)
            }
        }
        await refreshDirectory()
        await syncMiaoWallet()
        for client in clients.values {
            await client.scene(sceneID, phase: .active)
            if client.ready {
                await client.refreshLists()
                await client.loadInbox()
            } else {
                await client.reconnectNow()
            }
        }
        await refreshBadge()
    }

    func revokeAccountHost(_ hostID: String) async -> String? {
        guard accountSignedIn, let account else { return "请先登录中继账号" }
        let generation = accountEpoch
        do {
            try await account.revokeHost(hostID)
            guard generation == accountEpoch, accountSignedIn else { return nil }
            let matchingLocal = hosts.filter { $0.host.target.hostID == hostID }
            for record in matchingLocal {
                await forget(record.id)
            }
            discoveredHosts.removeAll { $0.hostID == hostID }
            await refreshDirectory()
            return nil
        } catch {
            let message = accountMessage(error)
            accountError = message
            return message
        }
    }

    private func admitSignedInHosts(_ directory: [HubDirectoryHost], account: HubAccount, epoch: Int) async throws {
        guard let registry else { return }
        let profile = try await account.authenticatedProfile()
        let accountID = profile.id
        persistAccountProfile(profile)
        let origin = await account.origin
        let key = try await identity.loadOrCreate()
        try await registry.synchronizeAccount(hubURL: origin, accountID: accountID, directory: directory)
        for host in directory where host.online && host.revokedAt == nil {
            if try await registry.isAccountHostHidden(hubURL: origin, accountID: accountID, hostID: host.hostID) { continue }
            guard epoch == accountEpoch, accountSignedIn else { throw HubAccountError.superseded }
            let existing = hosts.first { $0.host.hubURL == origin && $0.host.target.hostID == host.hostID && $0.accountID == accountID }
            if let existing, existing.host.target.runtimeID == host.runtimeID, !existing.expired {
                if let client = clients[existing.id], !client.ready {
                    if client.state == .authorizationBlocked {
                        await client.authorizationRestored()
                    } else if client.state == .offline {
                        await client.reconnectNow()
                    }
                }
                continue
            }
            // One unavailable computer must not hide the other account computers.
            do {
                let admitted = try await HubConnection.autoAdmit(account: account, discovered: host, identity: key,
                    accountAccess: true, existingID: existing?.id,
                    persist: { record, grant in try await registry.admitSignedIn(host: record, grant: grant, accountID: accountID) },
                    reconcile: { _ in throw RemoteRPCError.disconnected })
                await admitted.connection.close()
            } catch {
                guard epoch == accountEpoch, accountSignedIn else { throw HubAccountError.superseded }
                accountError = accountMessage(error)
            }
        }
        try await reload()
    }

    private func clearEnrollment() async {
        await enrollment?.cancel(); enrollment = nil
        enrollmentRequest = ""; enrollmentIncoming = ""; enrollmentResponse = ""; enrollmentApproved = ""; enrollmentPin = ""; enrollmentSigner = ""
        enrollmentSignerConsent = false; enrollmentIndependentPin = false; enrollmentError = nil; enrollmentComplete = false
    }

    var incomingEnrollmentSummary: String {
        guard enrollmentIncoming.utf8.count <= 8192,
              let request = try? AccountEnrollmentRequest.decode(Data(enrollmentIncoming.utf8)) else { return "请输入新设备直接提供的注册码" }
        return request.payload.label + "\n" + request.payload.publicKey
    }

    func initializeAccountSigner() async {
        guard enrollmentSignerConsent, !accountBusy, !enrollmentBusy, accountSignedIn, let account, let enrollmentStore else { return }
        enrollmentBusy = true; enrollmentError = nil; enrollmentComplete = false
        let epoch = accountEpoch
        defer { enrollmentBusy = false }
        do {
            let key = try await identity.loadOrCreate()
            let id = try await account.authenticatedAccountID()
            let origin = (await account.origin).absoluteString
            let existing = try await account.roster()
            guard epoch == accountEpoch, accountSignedIn else { throw HubAccountError.superseded }
            let rooted = try AcceptedAccountEnrollment.root(identity: key, hubURL: origin, accountID: id, paired: hosts,
                existing: existing, allowLoopbackHTTP: AppTestConfiguration.allowLoopbackHTTP)
            if existing == nil { _ = try await account.publishRoster(rooted.roster) }
            guard epoch == accountEpoch, accountSignedIn else { throw HubAccountError.superseded }
            try await enrollmentStore.accept(rooted)
            guard epoch == accountEpoch, accountSignedIn else { return }
            enrollmentSigner = publicKey(key)
        } catch { if epoch == accountEpoch { enrollmentError = "初始化未完成。请先独立配对电脑，并在电脑明确选择此设备作为账号签名设备。" } }
    }

    func createEnrollmentRequest() async {
        guard !accountBusy, !enrollmentBusy, accountSignedIn, let account else { return }
        enrollmentBusy = true; enrollmentError = nil; enrollmentComplete = false
        let epoch = accountEpoch
        defer { enrollmentBusy = false }
        do {
            let key = try await identity.loadOrCreate()
            let id = try await account.authenticatedAccountID()
            guard epoch == accountEpoch, accountSignedIn else { throw HubAccountError.superseded }
            if enrollment == nil { enrollment = AccountEnrollment(identity: key) }
            let request = try await enrollment!.begin(hubURL: (await account.origin).absoluteString, accountID: id, label: "iOS 设备",
                allowLoopbackHTTP: AppTestConfiguration.allowLoopbackHTTP)
            guard epoch == accountEpoch, accountSignedIn else { return }
            enrollmentRequest = String(decoding: request, as: UTF8.self)
        } catch { if epoch == accountEpoch { enrollmentError = "无法生成注册码，请检查账号连接后重试。" } }
    }

    func approveEnrollmentRequest() async {
        guard !accountBusy, !enrollmentBusy, accountSignedIn, let account, let enrollmentStore else { return }
        enrollmentBusy = true; enrollmentError = nil; enrollmentResponse = ""
        let epoch = accountEpoch
        defer { enrollmentBusy = false }
        do {
            guard enrollmentIncoming.utf8.count <= 8192 else { throw AccountRosterError.malformed }
            let request = try AccountEnrollmentRequest.decode(Data(enrollmentIncoming.utf8))
            let id = try await account.authenticatedAccountID()
            let origin = (await account.origin).absoluteString
            guard let roster = try await account.roster() else { throw AccountRosterError.untrustedSigner }
            let current = try await enrollmentStore.refresh(roster, hubURL: origin, accountID: id)
            guard epoch == accountEpoch, accountSignedIn else { throw HubAccountError.superseded }
            let key = try await identity.loadOrCreate()
            let approved = try AccountEnrollmentApproval.approve(identity: key, request: request, hubURL: origin,
                current: current.roster, authority: current.authority, pairedHosts: current.hosts,
                allowLoopbackHTTP: AppTestConfiguration.allowLoopbackHTTP)
            let published = try await account.publishRoster(approved.roster)
            guard epoch == accountEpoch, accountSignedIn else { throw HubAccountError.superseded }
            _ = try await enrollmentStore.refresh(published, hubURL: origin, accountID: id)
            guard epoch == accountEpoch, accountSignedIn else { return }
            enrollmentResponse = String(decoding: try JSONEncoder().encode(approved), as: UTF8.self)
            enrollmentSigner = publicKey(key)
        } catch { if epoch == accountEpoch { enrollmentError = "批准未完成。请核对注册码、签名设备资格与账号后重试。" } }
    }

    func receiveEnrollmentApproval() async {
        guard enrollmentIndependentPin, !accountBusy, !enrollmentBusy, accountSignedIn, let account, let enrollment, let enrollmentStore else {
            // A disabled-looking button that silently ignores taps is a dead end for
            // the person holding the phone; surface exactly what is not ready.
            var missing: [String] = []
            if !enrollmentIndependentPin { missing.append("独立来源确认") }
            if !accountSignedIn || account == nil { missing.append("账号登录") }
            if enrollment == nil { missing.append("注册会话") }
            if enrollmentStore == nil { missing.append("本地信任存储") }
            if accountBusy || enrollmentBusy { missing.append("其他操作进行中") }
            enrollmentError = missing.isEmpty ? "注册入口异常，请重试" : "暂不能完成注册：缺" + missing.joined(separator: "、")
            return
        }
        enrollmentBusy = true; enrollmentError = nil; enrollmentComplete = false
        let epoch = accountEpoch
        defer { enrollmentBusy = false }
        do {
            guard enrollmentApproved.utf8.count <= 131072 else { throw AccountRosterError.malformed }
            let id = try await account.authenticatedAccountID()
            let accepted = try await enrollment.receive(Data(enrollmentApproved.utf8), trustedSignerKey: enrollmentPin.trimmingCharacters(in: .whitespacesAndNewlines),
                allowLoopbackHTTP: AppTestConfiguration.allowLoopbackHTTP)
            guard epoch == accountEpoch, accountSignedIn, accepted.authority.accountID == id,
                  accepted.hubURL == (await account.origin).absoluteString else { throw HubAccountError.superseded }
            try await enrollmentStore.accept(accepted)
            guard epoch == accountEpoch, accountSignedIn else { return }
            enrollmentRequest = ""; enrollmentApproved = ""
            await refreshDirectory()
            guard epoch == accountEpoch, accountSignedIn else { return }
            if let accountError { enrollmentError = accountError }
            else { enrollmentComplete = true }
        } catch { if epoch == accountEpoch { enrollmentError = "注册未完成。请使用已信任设备直接提供的批准结果和签名公钥。" } }
    }

    private func admitAccountHosts(_ directory: [HubDirectoryHost], account: HubAccount, epoch: Int, allowAuto: Bool = false) async throws {
        guard let registry else { return }
        let id = try await account.authenticatedAccountID()
        let origin = (await account.origin).absoluteString
        guard epoch == accountEpoch, accountSignedIn else { throw HubAccountError.superseded }
        let key = try await identity.loadOrCreate()
        let saved = try await enrollmentStore?.account(hubURL: origin, accountID: id)
        var roster: AcceptedAccountEnrollment?
        if let enrollmentStore, saved != nil {
            guard let live = try await account.roster() else { throw AccountRosterError.untrustedSigner }
            let current = try await enrollmentStore.refresh(live, hubURL: origin, accountID: id)
            guard epoch == accountEpoch, accountSignedIn else { throw HubAccountError.superseded }
            guard current.roster.roster.devices.contains(where: { $0.publicKey == publicKey(key) }) else {
                for record in hosts where record.host.hubURL.absoluteString == origin && (saved?.hosts.contains(where: { $0.hostID == record.host.target.hostID }) ?? false) {
                    await clients[record.id]?.close()
                }
                throw RemoteConnectionError.authorizationBlocked
            }
            roster = current
        }
        for host in directory where host.online && host.revokedAt == nil {
            guard epoch == accountEpoch, accountSignedIn else { throw HubAccountError.superseded }
            let existing = hosts.first { $0.host.hubURL.absoluteString == origin && $0.host.target.hostID == host.hostID && $0.host.target.runtimeID == host.runtimeID }
            if let current = roster, current.hosts.contains(where: { $0.hostID == host.hostID }) {
                let admitted = try await HubConnection.admit(account: account, enrollment: current, discovered: host, identity: key, existingID: existing?.id,
                    persist: { record, grant in try await registry.admitAccount(host: record, grant: grant, enrollment: current) },
                    reconcile: { _ in throw RemoteRPCError.disconnected })
                await admitted.connection.close()
            } else if allowAuto {
                let admitted = try await HubConnection.autoAdmit(account: account, discovered: host, identity: key,
                    persist: { record, grant in try await registry.admitAuto(host: record, grant: grant) },
                    reconcile: { _ in throw RemoteRPCError.disconnected })
                await admitted.connection.close()
            }
            guard epoch == accountEpoch, accountSignedIn else { throw HubAccountError.superseded }
        }
        try await reload()
    }

    private func accountMessage(_ error: Error) -> String {
        if let urlError = error as? URLError {
            switch urlError.code {
            case .timedOut: return "连接中继超时，请检查网络或代理设置后重试"
            case .notConnectedToInternet: return "当前无网络连接，请检查网络后重试"
            case .cannotFindHost, .dnsLookupFailed: return "无法解析中继域名，请检查 DNS 或切换网络后重试"
            case .secureConnectionFailed, .serverCertificateUntrusted: return "与中继建立安全连接失败，请检查网络或代理设置"
            default: return "暂时无法连接中继，请检查网络后重试"
            }
        }
        switch error {
        case HubAccountError.invalidEndpoint: return "请输入电脑配置的 HTTPS 中继地址"
        case HubAccountError.authenticationRequired: return "登录已失效，请重新登录中继"
        case HubAccountError.invalidCredentials, HubAccountError.rejected(401), HubAccountError.rejected(403): return "登录未成功，请核对邮箱、密码和中继地址"
        case HubAccountError.rejected(404): return "这个中继不支持此功能，请更新 App 或核对中继地址"
        case HubAccountError.rejected(let status): return "中继服务响应异常（HTTP \(status)），请稍后重试"
        case HubAccountError.malformed: return "中继返回数据异常，请稍后重试或更新 App"
        case HubAccountError.storage: return "设备凭证暂时不可用，请解锁后重试"
        case RemoteConnectionError.authorizationBlocked: return "账号远控接入被拒绝，请确认电脑与中继支持账号接入，且两端登录的是同一账号"
        case RemoteConnectionError.protocolIncompatible: return "请更新电脑和 App 后重试账号远控"
        default: return "暂时无法连接中继，请检查网络后重试"
        }
    }

    private func pending(_ value: String) { fingerprint = value; pairing = "请在电脑上核对指纹并批准" }
    func cancelPairing() { pairTask?.cancel() }

    func scene(_ id: UUID, phase: ScenePhase) {
        scenes[id] = phase
        for client in clients.values where client.record.accountID != nil {
            Task { await client.scene(id, phase: phase) }
        }
        if phase == .active {
            if accountSignedIn { Task { await refreshDirectory() } }
            if !notificationsBusy { Task { await restoreNotifications() } }
        }
        if scenes.values.allSatisfy({ $0 == .background }) { cancelPairing() }
    }

    func removeScene(_ id: UUID) {
        scenes.removeValue(forKey: id)
        for client in clients.values where client.record.accountID != nil {
            Task { await client.removeScene(id) }
        }
        if scenes.values.allSatisfy({ $0 == .background }) { cancelPairing() }
    }

    func forget(_ id: UUID) async {
        do {
            let client = clients[id]
            let accountID: String?
            if let account, await account.origin == client?.record.host.hubURL {
                accountID = try? await account.authenticatedAccountID()
            } else { accountID = nil }
            try await registry?.forget(id, accountID: accountID)
            await client?.close()
            try await client?.store.clear()
            clients[id] = nil
            try await reload()
        } catch { self.error = userMessage(error) }
    }
}

struct SessionSummary: Identifiable {
    let id: String
    let title: String
    let projectID: String
    /// Present in `time` only while archived; the wire omits the key otherwise.
    let archived: Bool
    let pinned: Bool
    let active: Bool
    /// `Session.Info.share.url` when the host published the session; absent otherwise.
    let share: String?
    /// `Session.Info.time` always carries both; the list uses updated for the
    /// "last active" line and for deciding what deserves attention first.
    let updated: Date?
    let created: Date?
    init?(_ value: JSONValue) {
        guard let id = value["id"]?.string, let title = value["title"]?.string, let projectID = value["projectID"]?.string else { return nil }
        self.id = id; self.title = title; self.projectID = projectID
        let time = value["time"]
        archived = time?["archived"] != nil
        pinned = time?["pinned"] != nil
        active = value["active"]?.bool == true || projectID == "mtty"
        share = value["share"]?["url"]?.string
        updated = time?["updated"]?.number.map { Date(timeIntervalSince1970: $0 / 1000) }
        created = time?["created"]?.number.map { Date(timeIntervalSince1970: $0 / 1000) }
    }
}

struct RemoteFileMetadata: Sendable, Equatable {
    let path: String
    let name: String
    let size: Int64
    let mimeType: String
    var mtimeMs: Int64? = nil
}

enum RemoteFileProbeResult: Sendable, Equatable {
    case found(RemoteFileMetadata)
    case missing
    case unavailable
}

struct RemoteDownloadedFile: Identifiable, Sendable, Equatable {
    let id = UUID()
    let remotePath: String
    let localURL: URL
    let name: String
    let size: Int64
    let mimeType: String

    var isSvg: Bool {
        let ext = (name as NSString).pathExtension.lowercased()
        return ext == "svg" || mimeType.lowercased().hasPrefix("image/svg")
    }

    var isImage: Bool {
        !isSvg && mimeType.lowercased().hasPrefix("image/")
    }

    var isVideo: Bool {
        mimeType.lowercased().hasPrefix("video/")
    }

    static func == (lhs: Self, rhs: Self) -> Bool {
        lhs.id == rhs.id && lhs.localURL == rhs.localURL
    }
}

struct NotificationDestination: Identifiable {
    let id = UUID()
    let hostID: UUID
    let summary: SessionSummary
}

@MainActor @Observable
final class HostClient {
    var record: AuthorizedHost
    let identity: DeviceIdentity
    let scope: AuthorizationScope
    let store: CheckpointStore
    var state: RemoteConnectionState = .quiescent
    var capabilities = HostCapabilities.legacy
    var projects: [JSONValue] = []
    var lists: [String: [SessionSummary]] = [:]
    var next: [String: String] = [:]
    var sessions: [String: RemoteSession] = [:]
    var operations: [PendingOperation] = []
    var error: String?
    /// `provider.list` projection for the settings screen; never holds credentials.
    var providers: ProviderDirectory?
    var providersError: String?
    /// Sessions with a permission or question waiting, newest first.
    var inbox: [InboxEntry] = []
    var inboxError: String?
    var sendingTargets = Set<String>()
    var loadingMore = Set<String>()
    private(set) var runtimeID: String
    private var connection: HubConnection?
    private let account: HubAccount?
    private let registry: HostRegistry?
    private var observer: Task<Void, Never>?
    private var sceneIDs = Set<UUID>()
    private var deferredBackgroundScenes = Set<UUID>()
    private var backgroundGraceTask: Task<Void, Never>?
    private var closed = false
    private var writes = 0
    private var activeSends = 0
    private struct CachedFileStat {
        let metadata: RemoteFileMetadata?
        let cachedAt: Date
    }

    private var fileStatCache: [String: CachedFileStat] = [:]
    private var filePrefetchCache: [String: RemoteDownloadedFile] = [:]
    private var inFlightDownloads: [String: Task<RemoteDownloadedFile, Error>] = [:]
    private var lanUnreachableUntil: Date?
    private var backgroundTaskID: UIBackgroundTaskIdentifier = .invalid
    private var coordinator: ConnectionCoordinator!
    var ready: Bool { state == .ready && !record.expired && !closed }
    var connectionDescription: String {
        if record.expired { return "授权已过期，请在电脑上重新配对" }
        switch state {
        case .ready: return "已连接"
        case .connecting: return "正在连接…"
        case .syncing: return "正在同步会话…"
        case .authorizationBlocked: return "授权需要重新核对"
        case .protocolBlocked: return "请更新电脑和 App 的版本"
        case .offline: return "离线，回到前台后会重新连接"
        case .draining: return "正在断开连接…"
        case .quiescent: return "等待连接"
        }
    }
    func sending(_ sessionID: String) -> Bool { sendingTargets.contains(sessionID) }

    func pendingCount(_ sessionID: String) -> Int {
        inbox.first(where: { $0.sessionID == sessionID })?.count ?? 0
    }

    var totalPending: Int { inbox.reduce(0) { $0 + $1.count } }

    init(record: AuthorizedHost, identity: DeviceIdentity, directory: URL, account: HubAccount? = nil, registry: HostRegistry? = nil) throws {
        self.record = record; self.identity = identity; self.account = account; self.registry = registry
        runtimeID = record.host.target.runtimeID
        scope = AuthorizationScope(deviceID: record.grant.publicKey, grantID: record.grant.id, hostID: record.host.target.hostID)
        store = try CheckpointStore(directory: directory, scope: scope)
        coordinator = ConnectionCoordinator { [weak self] in
            guard let self else { throw RemoteRPCError.disconnected }
            return try await self.connect()
        }
        observer = Task { [weak self, coordinator] in
            guard let coordinator else { return }
            for await value in await coordinator.updates() {
                guard let self, !self.closed else { return }
                self.state = value
                if value == .ready {
                    self.error = nil
                    self.sessions.values.forEach { $0.resume() }
                }
                if value != .ready { self.sessions.values.forEach { $0.pause() } }
            }
        }
    }

    private func connect() async throws -> HubConnection {
        if let accountID = record.accountID, let account {
            guard !closed, try await account.authenticatedAccountID() == accountID else {
                throw RemoteConnectionError.authorizationBlocked
            }
            let directory = try await account.cachedOrFreshHosts()
            guard !closed else { throw RemoteRPCError.disconnected }
            let matching = directory.filter { $0.hostID == record.host.target.hostID }
            if matching.contains(where: { $0.revokedAt != nil }) {
                throw RemoteConnectionError.authorizationBlocked
            }
            guard let discovered = matching.first(where: { $0.online && $0.revokedAt == nil && $0.runtimeID != nil }) else {
                throw RemoteRPCError.disconnected
            }
            let registry = self.registry
            let admitted = try await HubConnection.autoAdmit(account: account, discovered: discovered, identity: identity.loadOrCreate(),
                accountAccess: true, existingID: record.id,
                persist: { host, grant in try await registry?.admitSignedIn(host: host, grant: grant, accountID: accountID) },
                reconcile: { [weak self] connection in
                    guard let self else { throw RemoteRPCError.disconnected }
                    try await self.synchronize(connection)
                })
            guard !closed else { await admitted.connection.close(); throw RemoteRPCError.disconnected }
            record = AuthorizedHost(host: admitted.host, grant: admitted.grant, accountID: accountID)
            runtimeID = admitted.host.target.runtimeID
            sessions.values.forEach { $0.updateRuntime(admitted.host.target.runtimeID) }
            connection = admitted.connection
            return admitted.connection
        }
        guard !record.expired, !closed, account != nil || AppTestConfiguration.allowLegacyTransport else {
            throw RemoteConnectionError.authorizationBlocked
        }
        let opened = try await HubConnection.open(host: record.host, identity: identity.loadOrCreate(), allowLoopbackHTTP: AppTestConfiguration.allowLoopbackHTTP, account: account) { [weak self] connection in
            guard let self else { throw RemoteRPCError.disconnected }
            try await self.synchronize(connection)
        }
        if closed { await opened.close(); throw RemoteRPCError.disconnected }
        let target = await opened.target
        guard !closed else { await opened.close(); throw RemoteRPCError.disconnected }
        runtimeID = target.runtimeID
        sessions.values.forEach { $0.updateRuntime(target.runtimeID) }
        connection = opened
        return opened
    }

    private func synchronize(_ connection: HubConnection) async throws {
        guard !closed else { throw CancellationError() }
        capabilities = await connection.capabilities
        writes += 1
        defer { writes -= 1 }
        // Query uncertain operations with their original IDs and payloads. Never resend them here.
        for operation in try await store.reconciliation() {
            do {
                let result = try await connection.request(.operationGet, sessionID: operation.target.sessionID,
                    projectID: operation.target.projectID, payload: .object(["operationID": .string(operation.id.uuidString.lowercased())]))
                guard !closed else { throw CancellationError() }
                if let status = operationStatus(result["status"]?.string) {
                    try await store.resolve(operation.id, status: status, result: JSONEncoder().encode(result))
                }
            } catch RemoteRPCError.rejected(let code) where code != "uncertain" {
                try? await store.resolve(operation.id, status: .rejected)
            }
        }
        operations = try await store.snapshot().operations
        if record.accountID != nil {
            async let projectsTask = connection.request(.projectList)
            async let sessionsTask = connection.request(.sessionList, projectID: nil, payload: .object(["limit": .number(100)]))
            let (projects, sessionPage) = try await (projectsTask, sessionsTask)
            guard !closed else { throw CancellationError() }
            guard let data = projects["data"]?.array,
                  let listData = sessionPage["data"]?.array else { throw RemoteConnectionError.protocolIncompatible }
            let values = listData.compactMap(SessionSummary.init)
            guard values.count == listData.count else { throw RemoteConnectionError.protocolIncompatible }
            self.projects = data
            lists[""] = values
            next[""] = sessionPage["cursor"]?["next"]?.string
        } else {
            let projects = try await connection.request(.projectList)
            guard !closed else { throw CancellationError() }
            guard let data = projects["data"]?.array else { throw RemoteConnectionError.protocolIncompatible }
            self.projects = data
            if record.grant.sessionIDs.count > 0 { try await loadList(nil, connection: connection) }
            for project in record.grant.projectIDs { try await loadList(project, connection: connection) }
        }
    }

    func beginSend() {
        activeSends += 1
        ensureBackgroundTask(named: "miao.remote.send")
    }

    func endSend() {
        activeSends = max(0, activeSends - 1)
        guard activeSends == 0 else { return }
        if !deferredBackgroundScenes.isEmpty, backgroundGraceTask == nil {
            flushDeferredBackgroundScenes()
        }
        if deferredBackgroundScenes.isEmpty {
            endBackgroundTaskIfNeeded()
        }
    }

    private func ensureBackgroundTask(named name: String) {
        guard backgroundTaskID == .invalid else { return }
        backgroundTaskID = UIApplication.shared.beginBackgroundTask(withName: name) { [weak self] in
            Task { @MainActor [weak self] in
                self?.expireBackgroundHold()
            }
        }
    }

    private func expireBackgroundHold() {
        backgroundGraceTask?.cancel()
        backgroundGraceTask = nil
        flushDeferredBackgroundScenes()
        endBackgroundTaskIfNeeded()
    }

    private func flushDeferredBackgroundScenes() {
        guard !deferredBackgroundScenes.isEmpty else { return }
        let pending = deferredBackgroundScenes
        deferredBackgroundScenes.removeAll()
        guard !closed else { return }
        for id in pending {
            Task { await coordinator.scene(id, phase: .background) }
        }
    }

    private func endBackgroundTaskIfNeeded() {
        guard backgroundTaskID != .invalid else { return }
        let id = backgroundTaskID
        backgroundTaskID = .invalid
        UIApplication.shared.endBackgroundTask(id)
    }

    func scene(_ id: UUID, phase: ScenePhase) async {
        guard !closed else { return }
        sceneIDs.insert(id)
        if phase == .background {
            // Keep the relay connection warm for the full background execution budget
            // iOS grants (instead of stopping early at a fixed timer), then quiesce
            // cleanly right before iOS suspends the process.
            deferredBackgroundScenes.insert(id)
            ensureBackgroundTask(named: "miao.remote.keepalive")
            backgroundGraceTask?.cancel()
            backgroundGraceTask = Task { @MainActor [weak self] in
                let deadline = Date().addingTimeInterval(60)
                while let self, !Task.isCancelled, Date() < deadline {
                    let remaining = UIApplication.shared.backgroundTimeRemaining
                    if remaining.isFinite && remaining <= 3.0 {
                        break
                    }
                    try? await Task.sleep(for: .milliseconds(500))
                }
                guard !Task.isCancelled, let self else { return }
                self.backgroundGraceTask = nil
                guard self.activeSends == 0 else { return }
                self.flushDeferredBackgroundScenes()
                self.endBackgroundTaskIfNeeded()
            }
            return
        }
        deferredBackgroundScenes.remove(id)
        if deferredBackgroundScenes.isEmpty {
            backgroundGraceTask?.cancel()
            backgroundGraceTask = nil
            if activeSends == 0 { endBackgroundTaskIfNeeded() }
        }
        await coordinator.scene(id, phase: phase == .active ? .active : .inactive)
    }

    func removeScene(_ id: UUID) async {
        sceneIDs.remove(id)
        deferredBackgroundScenes.remove(id)
        if deferredBackgroundScenes.isEmpty {
            backgroundGraceTask?.cancel()
            backgroundGraceTask = nil
            if activeSends == 0 { endBackgroundTaskIfNeeded() }
        }
        await coordinator.removeScene(id)
    }

    func authorizationRestored() async {
        guard !closed else { return }
        await coordinator.authorizationRestored()
    }

    func reconnectNow() async {
        guard !closed else { return }
        error = nil
        await coordinator.forceReconnect()
    }

    func close() async {
        closed = true; observer?.cancel()
        backgroundGraceTask?.cancel()
        backgroundGraceTask = nil
        deferredBackgroundScenes.removeAll()
        endBackgroundTaskIfNeeded()
        for id in sceneIDs { await coordinator.removeScene(id) }
        await connection?.close()
        for session in sessions.values { await session.drain() }
        while writes > 0 { try? await Task.sleep(for: .milliseconds(20)) }
        state = .quiescent
    }

    func request(_ method: RemoteMethod, sessionID: String? = nil, projectID: String? = nil,
                 operationID: UUID? = nil, payload: JSONValue = .object([:])) async throws -> JSONValue {
        guard ready, let connection else { throw RemoteRPCError.disconnected }
        return try await connection.request(method, sessionID: sessionID, projectID: projectID,
                                            operationID: operationID, payload: payload)
    }

    private func loadList(_ project: String?, connection: HubConnection, more: Bool = false,
                          search: String? = nil) async throws {
        let key = project ?? ""
        var payload: [String: JSONValue] = ["limit": .number(100)]
        if let search { payload["search"] = .string(search) }
        else if more, let cursor = next[key] { payload["cursor"] = .string(cursor) }
        let result = try await connection.request(.sessionList, projectID: project, payload: .object(payload))
        guard !closed else { throw CancellationError() }
        guard let data = result["data"]?.array else { throw RemoteConnectionError.protocolIncompatible }
        let values = data.compactMap(SessionSummary.init)
        guard values.count == data.count else { throw RemoteConnectionError.protocolIncompatible }
        lists[key] = more ? (lists[key] ?? []) + values : values
        next[key] = result["cursor"]?["next"]?.string
    }

    func refreshLists(more: String? = nil, search: String? = nil) async {
        guard ready, let connection else { return }
        do {
            if let more { try await loadList(more.isEmpty ? nil : more, connection: connection, more: true); return }
            if record.accountID != nil {
                try await loadList(nil, connection: connection, search: search)
            } else {
                if record.grant.sessionIDs.count > 0 {
                    try await loadList(nil, connection: connection, search: search)
                }
                for project in record.grant.projectIDs {
                    try await loadList(project, connection: connection, search: search)
                }
            }
        } catch { self.error = userMessage(error) }
    }

    func reconcileOperations() async {
        guard ready, let connection else { return }
        writes += 1
        defer { writes -= 1 }
        do {
            for operation in try await store.reconciliation() {
                do {
                    let result = try await connection.request(.operationGet, sessionID: operation.target.sessionID,
                        projectID: operation.target.projectID, payload: .object(["operationID": .string(operation.id.uuidString.lowercased())]))
                    guard !closed else { throw CancellationError() }
                    if let status = operationStatus(result["status"]?.string) {
                        try await store.resolve(operation.id, status: status, result: JSONEncoder().encode(result))
                    }
                } catch RemoteRPCError.rejected(let code) where code != "uncertain" {
                    try? await store.resolve(operation.id, status: .rejected)
                }
            }
            operations = try await store.snapshot().operations
        } catch { self.error = userMessage(error) }
    }

    func session(_ summary: SessionSummary) -> RemoteSession {
        if let value = sessions[summary.id] { return value }
        let value = RemoteSession(summary: summary, client: self)
        sessions[summary.id] = value
        return value
    }

    @discardableResult
    func mutate(_ method: RemoteMethod, kind: OperationKind, target: OperationTarget, payload: JSONValue,
                operationID: UUID? = nil, retrying: Bool = false) async throws -> JSONValue {
        let key = target.sessionID ?? "project:" + (target.projectID ?? "")
        guard ready, !sendingTargets.contains(key), let connection else { throw RemoteRPCError.disconnected }
        writes += 1; sendingTargets.insert(key)
        defer { writes -= 1; sendingTargets.remove(key) }
        let operation = PendingOperation(id: operationID ?? UUID(), scope: scope, target: target,
                                         kind: kind, payload: try JSONEncoder().encode(payload))
        let prepared = try await store.prepare(operation)
        if closed { throw CancellationError() }
        if retrying { try await store.markRetrying(prepared.id) }
        else { try await store.markSending(prepared.id) }
        do {
            let result = try await connection.request(method, sessionID: target.sessionID, projectID: target.projectID,
                                                      operationID: prepared.id, payload: payload)
            guard let status = operationStatus(result["status"]?.string) else { throw RemoteConnectionError.protocolIncompatible }
            try await store.resolve(prepared.id, status: status, result: JSONEncoder().encode(result))
            operations = try await store.snapshot().operations
            if status == .rejected || status == .outcomeUnknown { throw RemoteRPCError.rejected(result["code"]?.string ?? "uncertain") }
            return result
        } catch {
            if case RemoteRPCError.rejected(let code) = error, code != "uncertain" {
                try? await store.resolve(prepared.id, status: .rejected)
            }
            operations = (try? await store.snapshot().operations) ?? operations
            throw error
        }
    }

    func cachedRemoteFileProbe(path: String) -> RemoteFileProbeResult? {
        let trimmed = path.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty, let entry = fileStatCache[trimmed] else { return nil }
        return entry.metadata.map(RemoteFileProbeResult.found) ?? .missing
    }

    func isImmutableUploadPath(_ path: String) -> Bool {
        let normalized = path.replacingOccurrences(of: "\\", with: "/").lowercased()
        return normalized.contains("/uploads/up_") || normalized.contains("/uploads/msg_remote_")
    }

    private var persistentPreviewRoot: URL {
        let base = FileManager.default.urls(for: .cachesDirectory, in: .userDomainMask).first
            ?? FileManager.default.temporaryDirectory
        return base.appendingPathComponent("miao-remote-files", isDirectory: true)
    }

    private func immutableUploadDestination(remotePath: String, name: String) throws -> URL {
        let key = "\(record.host.target.hostID)|\(remotePath)"
        let digest = SHA256.hash(data: Data(key.utf8))
            .prefix(16)
            .map { String(format: "%02x", $0) }
            .joined()
        let cacheDir = persistentPreviewRoot
            .appendingPathComponent("uploads", isDirectory: true)
            .appendingPathComponent(digest, isDirectory: true)
        try FileManager.default.createDirectory(at: cacheDir, withIntermediateDirectories: true)
        let safeName = name.replacingOccurrences(of: "/", with: "_").replacingOccurrences(of: ":", with: "_")
        return cacheDir.appendingPathComponent(safeName.isEmpty ? "file.bin" : safeName)
    }

    func seedUploadedFileCache(remotePath: String, name: String, mimeType: String, data: Data, fileURL: URL?) {
        let trimmed = remotePath.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return }
        let maxCacheBytes: Int64 = 25 * 1024 * 1024
        guard let destination = try? immutableUploadDestination(remotePath: trimmed, name: name) else { return }
        let byteCount: Int64
        if !data.isEmpty {
            guard Int64(data.count) <= maxCacheBytes else { return }
            do {
                try data.write(to: destination, options: .atomic)
                byteCount = Int64(data.count)
            } catch {
                return
            }
        } else if let fileURL {
            let scoped = fileURL.startAccessingSecurityScopedResource()
            defer { if scoped { fileURL.stopAccessingSecurityScopedResource() } }
            let size = (try? fileURL.resourceValues(forKeys: [.fileSizeKey]).fileSize).map(Int64.init) ?? 0
            guard size > 0, size <= maxCacheBytes else { return }
            do {
                if FileManager.default.fileExists(atPath: destination.path) {
                    try FileManager.default.removeItem(at: destination)
                }
                try FileManager.default.copyItem(at: fileURL, to: destination)
                byteCount = size
            } catch {
                return
            }
        } else {
            return
        }
        let downloaded = RemoteDownloadedFile(
            remotePath: trimmed,
            localURL: destination,
            name: name,
            size: byteCount,
            mimeType: mimeType
        )
        filePrefetchCache[trimmed] = downloaded
    }

    func cachedDownloadedFile(path: String) -> RemoteDownloadedFile? {
        let trimmed = path.trimmingCharacters(in: .whitespacesAndNewlines)
        // Only immutable upload paths may bypass host mtime/size validation.
        // Normal workspace files can be overwritten in place and must validate via fsDownload(init).
        guard !trimmed.isEmpty, isImmutableUploadPath(trimmed) else { return nil }
        if let cached = filePrefetchCache[trimmed] {
            if FileManager.default.fileExists(atPath: cached.localURL.path) {
                return cached
            }
            filePrefetchCache.removeValue(forKey: trimmed)
        }
        let fileName = (trimmed as NSString).lastPathComponent
        if let destination = try? immutableUploadDestination(remotePath: trimmed, name: fileName),
           let attrs = try? FileManager.default.attributesOfItem(atPath: destination.path),
           let size = attrs[.size] as? Int64,
           size > 0 {
            let ext = (fileName as NSString).pathExtension
            let mime = UTType(filenameExtension: ext)?.preferredMIMEType ?? "application/octet-stream"
            let hydrated = RemoteDownloadedFile(
                remotePath: trimmed,
                localURL: destination,
                name: fileName.isEmpty ? "file.bin" : fileName,
                size: size,
                mimeType: mime
            )
            filePrefetchCache[trimmed] = hydrated
            return hydrated
        }
        return nil
    }

    private func previewTempDestination(resolvedPath: String, size: Int64, mtimeMs: Int64?, name: String) throws -> URL {
        if isImmutableUploadPath(resolvedPath) {
            return try immutableUploadDestination(remotePath: resolvedPath, name: name)
        }
        let key = "\(record.host.target.hostID)|\(resolvedPath)|\(size)|\(mtimeMs ?? 0)"
        let digest = SHA256.hash(data: Data(key.utf8))
            .prefix(12)
            .map { String(format: "%02x", $0) }
            .joined()
        let cacheDir = persistentPreviewRoot
            .appendingPathComponent("files", isDirectory: true)
            .appendingPathComponent(digest, isDirectory: true)
        try FileManager.default.createDirectory(at: cacheDir, withIntermediateDirectories: true)
        let safeName = name.replacingOccurrences(of: "/", with: "_").replacingOccurrences(of: ":", with: "_")
        return cacheDir.appendingPathComponent(safeName.isEmpty ? "file.bin" : safeName)
    }

    func probeRemoteFile(path: String) async -> RemoteFileProbeResult {
        let trimmed = path.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return .missing }
        if let entry = fileStatCache[trimmed],
           isImmutableUploadPath(trimmed) || Date().timeIntervalSince(entry.cachedAt) < 5 {
            return entry.metadata.map(RemoteFileProbeResult.found) ?? .missing
        }
        guard ready, record.grant.permissions.contains(.prompt) else { return .unavailable }
        do {
            let result = try await request(.fsDownload, payload: .object([
                "action": .string("stat"),
                "path": .string(trimmed),
            ]))
            let now = Date()
            guard result["exists"]?.bool == true,
                  result["isFile"]?.bool == true,
                  let resolvedPath = result["path"]?.string,
                  let name = result["name"]?.string else {
                fileStatCache[trimmed] = CachedFileStat(metadata: nil, cachedAt: now)
                return .missing
            }
            let size = max(0, Int64(result["size"]?.number ?? 0))
            let mtimeMs = result["mtimeMs"]?.number.map { Int64($0) }
            let mimeType = result["mimeType"]?.string ?? "application/octet-stream"
            let meta = RemoteFileMetadata(path: resolvedPath, name: name, size: size, mimeType: mimeType, mtimeMs: mtimeMs)
            let statEntry = CachedFileStat(metadata: meta, cachedAt: now)
            fileStatCache[trimmed] = statEntry
            fileStatCache[resolvedPath] = statEntry

            // Tiny files (<= 32 KiB) come inline with stat to warm the mtime-keyed disk cache.
            if let inlineB64 = result["inlineData"]?.string,
               let bytes = Data(base64Encoded: inlineB64),
               let destination = try? previewTempDestination(resolvedPath: resolvedPath, size: size, mtimeMs: mtimeMs, name: name) {
                try? bytes.write(to: destination, options: .atomic)
                if isImmutableUploadPath(resolvedPath) || isImmutableUploadPath(trimmed) {
                    let downloaded = RemoteDownloadedFile(
                        remotePath: resolvedPath,
                        localURL: destination,
                        name: name,
                        size: Int64(bytes.count),
                        mimeType: mimeType
                    )
                    filePrefetchCache[trimmed] = downloaded
                    filePrefetchCache[resolvedPath] = downloaded
                }
            }
            return .found(meta)
        } catch {
            return .unavailable
        }
    }

    func statRemoteFile(path: String) async -> RemoteFileMetadata? {
        if case .found(let meta) = await probeRemoteFile(path: path) {
            return meta
        }
        return nil
    }

    func downloadRemoteFileToTemp(
        path: String,
        onProgress: @MainActor @escaping (Double) -> Void
    ) async throws -> RemoteDownloadedFile {
        let trimmed = path.trimmingCharacters(in: .whitespacesAndNewlines)
        if let cached = cachedDownloadedFile(path: trimmed) {
            onProgress(1.0)
            return cached
        }
        if let existing = inFlightDownloads[trimmed] {
            let result = try await existing.value
            onProgress(1.0)
            return result
        }
        let task = Task<RemoteDownloadedFile, Error> { @MainActor in
            try await performDownloadRemoteFile(path: trimmed, onProgress: onProgress)
        }
        inFlightDownloads[trimmed] = task
        defer { inFlightDownloads.removeValue(forKey: trimmed) }
        return try await task.value
    }

    private func performDownloadRemoteFile(
        path: String,
        onProgress: @MainActor @escaping (Double) -> Void
    ) async throws -> RemoteDownloadedFile {
        if let cached = cachedDownloadedFile(path: path) {
            onProgress(1.0)
            return cached
        }
        guard ready else { throw RemoteRPCError.disconnected }
        let initRes = try await request(.fsDownload, payload: .object([
            "action": .string("init"),
            "path": .string(path),
        ]))
        guard let resolvedPath = initRes["path"]?.string,
              let name = initRes["name"]?.string else {
            throw RemoteRPCError.malformed
        }
        let trimmedPath = path.trimmingCharacters(in: .whitespacesAndNewlines)
        let size = max(0, Int64(initRes["size"]?.number ?? 0))
        let mtimeMs = initRes["mtimeMs"]?.number.map { Int64($0) }
        let mimeType = initRes["mimeType"]?.string ?? "application/octet-stream"
        let chunkBytes = max(4096, min(92 * 1024, Int(initRes["chunkBytes"]?.number ?? Double(92 * 1024))))
        let freshMeta = RemoteFileMetadata(path: resolvedPath, name: name, size: size, mimeType: mimeType, mtimeMs: mtimeMs)
        let statEntry = CachedFileStat(metadata: freshMeta, cachedAt: Date())
        fileStatCache[trimmedPath] = statEntry
        fileStatCache[resolvedPath] = statEntry
        let immutable = isImmutableUploadPath(resolvedPath) || isImmutableUploadPath(trimmedPath)

        let destination = try previewTempDestination(resolvedPath: resolvedPath, size: size, mtimeMs: mtimeMs, name: name)
        let cacheDir = destination.deletingLastPathComponent()

        // Fastest path: host returned small file (<= 64 KiB) inline in init response (1 single RPC, no LAN probe).
        if let inlineB64 = initRes["inlineData"]?.string,
           let bytes = Data(base64Encoded: inlineB64) {
            try bytes.write(to: destination, options: .atomic)
            let downloaded = RemoteDownloadedFile(
                remotePath: resolvedPath,
                localURL: destination,
                name: name,
                size: Int64(bytes.count),
                mimeType: mimeType
            )
            if immutable {
                filePrefetchCache[trimmedPath] = downloaded
                filePrefetchCache[resolvedPath] = downloaded
            }
            onProgress(1.0)
            return downloaded
        }

        if let attrs = try? FileManager.default.attributesOfItem(atPath: destination.path),
           let existingSize = attrs[.size] as? Int64,
           existingSize == size {
            let downloaded = RemoteDownloadedFile(
                remotePath: resolvedPath,
                localURL: destination,
                name: name,
                size: size,
                mimeType: mimeType
            )
            if immutable {
                filePrefetchCache[trimmedPath] = downloaded
                filePrefetchCache[resolvedPath] = downloaded
            }
            onProgress(1.0)
            return downloaded
        }

        // Fast path for larger files (> 512 KiB): stream directly over LAN HTTP when reachable.
        // Smaller files finish in 1 pipelined relay RTT, avoiding a 400ms off-LAN probe delay.
        let lanAllowed = (lanUnreachableUntil ?? .distantPast) <= Date()
        if size > 512 * 1024,
           lanAllowed,
           let direct = initRes["direct"]?.object,
           let token = direct["token"]?.string,
           !token.isEmpty,
           let urls = direct["urls"]?.array?.compactMap(\.string),
           !urls.isEmpty {
            if let lanURL = await probeLANEndpoint(urls) {
                do {
                    try await streamDirectDownload(
                        from: lanURL,
                        token: token,
                        to: destination,
                        expectedSize: size,
                        onProgress: onProgress
                    )
                    let downloaded = RemoteDownloadedFile(
                        remotePath: resolvedPath,
                        localURL: destination,
                        name: name,
                        size: size,
                        mimeType: mimeType
                    )
                    if immutable {
                        filePrefetchCache[trimmedPath] = downloaded
                        filePrefetchCache[resolvedPath] = downloaded
                    }
                    onProgress(1.0)
                    return downloaded
                } catch {
                    try? FileManager.default.removeItem(at: destination)
                }
            } else {
                lanUnreachableUntil = Date().addingTimeInterval(60)
            }
        }

        // Fallback path: end-to-end encrypted chunked RPC via hub.mtty.dev, pipelined 6 chunks concurrently.
        let tempPart = cacheDir.appendingPathComponent(".\(UUID().uuidString).part")
        FileManager.default.createFile(atPath: tempPart.path, contents: nil)
        let handle = try FileHandle(forWritingTo: tempPart)
        defer {
            try? handle.close()
            try? FileManager.default.removeItem(at: tempPart)
        }
        if size == 0 {
            onProgress(1.0)
        } else {
            var ranges: [(offset: Int64, length: Int)] = []
            var cursor: Int64 = 0
            while cursor < size {
                let len = Int(min(Int64(chunkBytes), size - cursor))
                ranges.append((cursor, len))
                cursor += Int64(len)
            }
            // Keep relay download concurrency at 3 (~380 KiB peak in-flight) so concurrent
            // chunks + session.events stay safely below mhub's 1 MiB MAX_BUFFERED_BYTES cap.
            let maxConcurrent = 3
            var completedBytes: Int64 = 0
            try await withThrowingTaskGroup(of: (Int64, Data).self) { group in
                var nextIndex = 0
                var inFlight = 0
                while nextIndex < ranges.count || inFlight > 0 {
                    while inFlight < maxConcurrent && nextIndex < ranges.count {
                        let slice = ranges[nextIndex]
                        nextIndex += 1
                        inFlight += 1
                        group.addTask { @MainActor in
                            try Task.checkCancellation()
                            let chunkRes = try await self.request(.fsDownload, payload: .object([
                                "action": .string("chunk"),
                                "path": .string(resolvedPath),
                                "offset": .number(Double(slice.offset)),
                                "length": .number(Double(slice.length)),
                            ]))
                            let b64 = chunkRes["data"]?.string ?? ""
                            guard let bytes = Data(base64Encoded: b64) else {
                                throw RemoteRPCError.malformed
                            }
                            if bytes.isEmpty && slice.length > 0 {
                                throw RemoteRPCError.malformed
                            }
                            return (slice.offset, bytes)
                        }
                    }
                    if let (chunkOffset, bytes) = try await group.next() {
                        inFlight -= 1
                        if !bytes.isEmpty {
                            try handle.seek(toOffset: UInt64(chunkOffset))
                            try handle.write(contentsOf: bytes)
                            completedBytes += Int64(bytes.count)
                            onProgress(min(1.0, Double(completedBytes) / Double(size)))
                        }
                    }
                }
            }
            if completedBytes != size {
                throw RemoteRPCError.malformed
            }
        }
        try handle.close()
        if FileManager.default.fileExists(atPath: destination.path) {
            try FileManager.default.removeItem(at: destination)
        }
        try FileManager.default.moveItem(at: tempPart, to: destination)
        let downloaded = RemoteDownloadedFile(
            remotePath: resolvedPath,
            localURL: destination,
            name: name,
            size: size,
            mimeType: mimeType
        )
        if immutable {
            filePrefetchCache[trimmedPath] = downloaded
            filePrefetchCache[resolvedPath] = downloaded
        }
        onProgress(1.0)
        return downloaded
    }

    private enum LANProbeRace: Sendable {
        case found(URL)
        case miss
        case deadline
    }

    private func probeLANEndpoint(_ rawURLs: [String]) async -> URL? {
        let candidates: [(target: URL, health: URL)] = rawURLs.compactMap { raw in
            guard let target = URL(string: raw),
                  var components = URLComponents(url: target, resolvingAgainstBaseURL: false) else { return nil }
            components.path = "/health"
            components.query = nil
            guard let health = components.url else { return nil }
            return (target, health)
        }
        guard !candidates.isEmpty else { return nil }
        let config = URLSessionConfiguration.ephemeral
        config.timeoutIntervalForRequest = 0.4
        config.timeoutIntervalForResource = 0.45
        config.waitsForConnectivity = false
        let probeSession = URLSession(configuration: config)
        defer { probeSession.invalidateAndCancel() }
        return await withTaskGroup(of: LANProbeRace.self) { group in
            group.addTask {
                try? await Task.sleep(for: .milliseconds(400))
                return .deadline
            }
            for pair in candidates {
                group.addTask {
                    var req = URLRequest(url: pair.health)
                    req.timeoutInterval = 0.4
                    guard let (_, response) = try? await probeSession.data(for: req),
                          let http = response as? HTTPURLResponse,
                          http.statusCode == 200 else { return .miss }
                    return .found(pair.target)
                }
            }
            for await outcome in group {
                switch outcome {
                case .found(let url):
                    group.cancelAll()
                    return url
                case .deadline:
                    group.cancelAll()
                    return nil
                case .miss:
                    continue
                }
            }
            return nil
        }
    }

    private func streamDirectDownload(
        from url: URL,
        token: String,
        to destination: URL,
        expectedSize: Int64,
        onProgress: @MainActor @escaping (Double) -> Void
    ) async throws {
        var req = URLRequest(url: url)
        req.httpMethod = "GET"
        req.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization")
        req.timeoutInterval = 30
        let config = URLSessionConfiguration.ephemeral
        config.timeoutIntervalForRequest = 30
        config.timeoutIntervalForResource = 300
        let urlSession = URLSession(configuration: config)
        defer { urlSession.invalidateAndCancel() }
        let (asyncBytes, response) = try await urlSession.bytes(for: req)
        guard let http = response as? HTTPURLResponse, (200...299).contains(http.statusCode) else {
            throw RemoteRPCError.disconnected
        }
        let tempPart = destination.deletingLastPathComponent().appendingPathComponent(".\(UUID().uuidString).lan")
        FileManager.default.createFile(atPath: tempPart.path, contents: nil)
        let handle = try FileHandle(forWritingTo: tempPart)
        defer {
            try? handle.close()
            try? FileManager.default.removeItem(at: tempPart)
        }
        var buffer = Data()
        buffer.reserveCapacity(64 * 1024)
        var received: Int64 = 0
        let total = expectedSize > 0 ? expectedSize : max(1, http.expectedContentLength)
        for try await byte in asyncBytes {
            buffer.append(byte)
            if buffer.count >= 64 * 1024 {
                try handle.write(contentsOf: buffer)
                received += Int64(buffer.count)
                buffer.removeAll(keepingCapacity: true)
                onProgress(min(0.99, Double(received) / Double(total)))
            }
        }
        if !buffer.isEmpty {
            try handle.write(contentsOf: buffer)
            received += Int64(buffer.count)
        }
        try handle.close()
        if expectedSize > 0 && received != expectedSize {
            throw RemoteRPCError.malformed
        }
        if FileManager.default.fileExists(atPath: destination.path) {
            try FileManager.default.removeItem(at: destination)
        }
        try FileManager.default.moveItem(at: tempPart, to: destination)
    }
}

/// A prompt the phone has already shown but the host has not yet confirmed.
/// It is deliberately short-lived: the durable timeline replaces it once the
/// admission event arrives.
struct OutboxPrompt: Identifiable, Equatable {
    enum Status: Equatable { case sending, accepted, failed, uncertain }
    let id: UUID
    let text: String
    let queued: Bool
    var immediate: Bool = false
    let attachments: [ComposerAttachment]
    var status: Status
    var detail: String?
    var retryable: Bool
    var retryOnReconnect: Bool = false
    var uploadedPaths: [String] = []
    var baselineUserCount: Int = 0
}

/// One admitted, still-queued prompt. The entry lives until the engine promotes
/// it into a user message; the transcript is the promotion signal, so a queued
/// row cannot outlive the message it became.
struct QueuedPrompt: Identifiable, Equatable {
    let id: UUID
    let text: String
    let at: Date
}

@MainActor @Observable
final class RemoteSession {
    let summary: SessionSummary
    private weak var client: HostClient?
    private var address: SessionAddress
    var timeline = SessionTimeline()
    private var live: LiveSessionProjection?
    /// Projection cache for the view; rebuilt only when timeline or live change.
    private(set) var displayed: [JSONValue] = []
    /// Bumped on every timeline/live change so the view can pin the scroll
    /// position without diffing whole timelines.
    private(set) var revision = 0
    /// Assistant message IDs that arrived after initial history sync; only
    /// these animate smoothly character-by-character so old history stays instant.
    private(set) var streamingIDs = Set<String>()
    /// Durable user message IDs that seamlessly replaced an already-shown
    /// accepted outbox bubble, avoiding a duplicate float-up animation.
    private(set) var settledOutboxIDs = Set<String>()
    private var initialHistoryLoaded = false
    private var knownAssistantIDs = Set<String>()
    private var wasRunning = false
    private var lastNotifiedPermissionID: String?
    private var lastNotifiedQuestionID: String?
    var pending: JSONValue = .object([:])
    /// Question IDs already answered or skipped on this device; suppresses
    /// stale terminal-screen re-detection while scrollback catches up.
    private(set) var answeredQuestionIDs = Set<String>()
    var draft = ""
    var error: String?
    var loading = true
    private(set) var loadingEarlier = false
    private(set) var hasEarlierHistory = false
    @ObservationIgnored var isUserDragging = false
    var diff: JSONValue?
    var outbox: [OutboxPrompt] = []
    /// Accepted-but-still-queued prompts, newest last. Cleared when the
    /// transcript shows the prompt promoted into a user message.
    var queuedPrompts: [QueuedPrompt] = []
    private var viewers = 0
    private var poll: Task<Void, Never>?
    private var backfill: Task<Void, Never>?
    private var earliestSeq: Int64?
    private var draftTail: Task<Void, Never>?
    private var checkpointTail: Task<Void, Never>?
    private var checkpointSavedAt = Date.distantPast
    private var checkpointDirty = false
    private var epoch = 0
    private var draftRevision = 0

    init(summary: SessionSummary, client: HostClient) {
        self.summary = summary; self.client = client
        address = SessionAddress(hostID: client.record.host.target.hostID, runtimeID: client.runtimeID, sessionID: summary.id)
        displayed = timeline.messages
    }
    func updateRuntime(_ runtimeID: String) {
        guard address.runtimeID != runtimeID else { return }
        pause()
        address = SessionAddress(hostID: address.hostID, runtimeID: runtimeID, sessionID: address.sessionID)
        // Reset the internal cursor so reconnect fetches latest-first (`tail: true`),
        // but keep the current `displayed` messages on screen until the fresh tail
        // arrives so reconnecting never flashes blank or replays from earliest.
        timeline = SessionTimeline()
        initialHistoryLoaded = false
        wasRunning = false
        earliestSeq = nil
        hasEarlierHistory = false
        loadingEarlier = false
        pending = .object([:])
        loading = true
        edit(draft)
    }
    func appear() { viewers += 1; resume() }
    /// Releasing the last viewer drops the in-memory timeline; re-viewing
    /// restores it from the checkpoint, so a long session cannot stay resident.
    func disappear() {
        viewers = max(0, viewers - 1)
        guard viewers == 0 else { return }
        pause()
        Task {
            let generation = epoch
            await flushCheckpoint()
            await flushDraft()
            guard epoch == generation else { return }
            // Keep modest sessions resident to avoid white flashes on quick return;
            // only evict very long timelines from memory once checkpointed to disk.
            if timeline.messages.count > 200 {
                timeline = SessionTimeline()
                initialHistoryLoaded = false
                earliestSeq = nil
                hasEarlierHistory = false
                loadingEarlier = false
                knownAssistantIDs.removeAll()
                streamingIDs.removeAll()
                settledOutboxIDs.removeAll()
                install(timeline, live: nil, bumpRevision: false)
                pending = .object([:])
                loading = true
            }
        }
    }
    func pause() {
        epoch += 1
        poll?.cancel()
        backfill?.cancel()
        backfill = nil
        loadingEarlier = false
        isUserDragging = false
        install(timeline, live: nil)
    }
    func drain() async {
        let old = poll
        pause()
        await old?.value
        await flushCheckpoint()
        await flushDraft()
    }

    func markQuestionAnswered(_ requestID: String) {
        let trimmed = requestID.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return }
        answeredQuestionIDs.insert(trimmed)
        pending = filteringAnsweredQuestions(from: pending)
    }

    private func filteringAnsweredQuestions(from value: JSONValue) -> JSONValue {
        guard !answeredQuestionIDs.isEmpty,
              var object = value.object,
              let questions = object["questions"]?.array else {
            return value
        }
        let remaining = questions.filter { item in
            let id = (item["id"]?.string ?? item["question_id"]?.string ?? "")
                .trimmingCharacters(in: .whitespacesAndNewlines)
            return id.isEmpty || !answeredQuestionIDs.contains(id)
        }
        if remaining.count == questions.count {
            return value
        }
        object["questions"] = .array(remaining)
        return .object(object)
    }

    func markRevealComplete(_ messageID: String) {
        streamingIDs.remove(messageID)
    }

    private var lastLiveRevision: Int64?
    private var lastLiveMessageID: String?
    private var lastSurfacedFailureSeq: Int64 = 0

    private var isTerminalSession: Bool {
        summary.projectID == "mtty"
    }

    private func isTerminalCommand(_ raw: String) -> Bool {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        if trimmed.hasPrefix("/") { return true }
        guard isTerminalSession else { return false }
        let firstWord = trimmed.split(whereSeparator: \.isWhitespace).first.map(String.init) ?? ""
        return ["exit", "quit", "logout", "miao", "agy", "claude", "codex", "gemini"].contains(firstWord)
    }

    private func isTerminalScreenTimeline(messages: [JSONValue]? = nil, liveMessageID: String? = nil) -> Bool {
        guard isTerminalSession else { return false }
        let activeLiveID = liveMessageID ?? lastLiveMessageID
        if activeLiveID?.hasPrefix("mtty_screen_") == true { return true }
        let list = messages ?? timeline.messages
        return list.contains(where: { $0["id"]?.string?.hasPrefix("mtty_screen_") == true })
    }

    private func install(
        _ value: SessionTimeline,
        live projection: LiveSessionProjection?,
        bumpRevision: Bool = true,
        terminalScreenUpdated: Bool = false
    ) {
        let nextDisplayed = projection?.displaying(value.messages) ?? value.messages
        for message in nextDisplayed where message["type"]?.string == "assistant" {
            if let id = message["id"]?.string, !id.isEmpty, knownAssistantIDs.insert(id).inserted, initialHistoryLoaded {
                streamingIDs.insert(id)
            }
        }
        let changed = value != timeline || nextDisplayed != displayed
        timeline = value
        live = projection
        reconcileAcceptedOutbox(in: value.messages, terminalScreenUpdated: terminalScreenUpdated)
        reconcileQueued()
        guard changed else { return }
        displayed = nextDisplayed
        if bumpRevision {
            revision += 1
        }
    }

    private func totalUserCount(in messages: [JSONValue]) -> Int {
        messages.reduce(0) { count, message in
            message["type"]?.string == "user" ? count + 1 : count
        }
    }

    private func reconcileAcceptedOutbox(in messages: [JSONValue], terminalScreenUpdated: Bool = false) {
        guard outbox.contains(where: { $0.status == .accepted }) else { return }
        let currentUsers = totalUserCount(in: messages)
        let latestUserID = messages.last(where: { $0["type"]?.string == "user" })?["id"]?.string
        outbox.removeAll { item in
            guard item.status == .accepted else { return false }
            if terminalScreenUpdated {
                return true
            }
            if currentUsers > item.baselineUserCount {
                if let latestUserID { settledOutboxIDs.insert(latestUserID) }
                return true
            }
            return false
        }
    }

    /// TUI slash commands and raw terminal commands (such as `/resume`, `exit`,
    /// `miao`, or shell commands in `mtty_screen_` mode) do not append a
    /// `USER_INPUT` turn to the transcript. Clear accepted items once
    /// `session.pending` surfaces an interactive picker/question or settles back
    /// to idle so they never get stuck showing permanent typing dots.
    private func reconcileSlashOutbox(with pendingValue: JSONValue) {
        let inTerminalScreen = isTerminalScreenTimeline()
        guard outbox.contains(where: { $0.status == .accepted && (inTerminalScreen || isTerminalCommand($0.text)) }) else {
            return
        }
        let hasQuestion = !(pendingValue["questions"]?.array ?? []).isEmpty
        let isRunning = pendingValue["execution"]?["type"]?.string == "running"
        guard hasQuestion || !isRunning else { return }
        outbox.removeAll { item in
            item.status == .accepted && (inTerminalScreen || isTerminalCommand(item.text))
        }
    }

    private func probePendingAfterSlashCommand() {
        let generation = epoch
        let sessionID = summary.id
        Task { [weak self] in
            try? await Task.sleep(for: .milliseconds(350))
            guard let self, self.epoch == generation, let client = self.client, client.ready else { return }
            if let value = try? await client.request(.sessionPending, sessionID: sessionID),
               self.epoch == generation {
                self.pending = self.filteringAnsweredQuestions(from: value)
                self.reconcileSlashOutbox(with: self.pending)
            }
        }
    }

    /// A queued prompt leaves the list when the engine promotes it: the
    /// transcript then carries a user message with the same text. Matching by
    /// text keeps the list honest without a queue RPC; identical texts clear
    /// oldest first so duplicates still drain in order.
    private func reconcileQueued() {
        guard !queuedPrompts.isEmpty else { return }
        let promoted = Set(timeline.messages.compactMap { message -> String? in
            guard message["type"]?.string == "user" else { return nil }
            return message["text"]?.string
        })
        queuedPrompts.removeAll { promoted.contains($0.text) }
    }

    func resume() {
        guard let client, client.ready else { return }
        let pendingRetries = outbox.filter { $0.retryOnReconnect }
        if !pendingRetries.isEmpty {
            for item in pendingRetries {
                if let index = outbox.firstIndex(where: { $0.id == item.id }) {
                    outbox[index].retryOnReconnect = false
                    outbox[index].status = .sending
                    outbox[index].detail = "正在继续发送…"
                }
            }
            Task { [weak self] in
                guard let self else { return }
                for item in pendingRetries {
                    await self.submit(item, retrying: false)
                }
            }
        }
        guard viewers > 0, poll == nil else { return }
        error = nil
        epoch += 1; let generation = epoch
        let revision = draftRevision
        let address = address
        poll = Task {
            defer {
                poll = nil
                if epoch != generation, viewers > 0, client.ready { resume() }
            }
            do {
                let checkpoint = try await client.store.snapshot()
                try Task.checkCancellation()
                guard epoch == generation else { return }
                if timeline.cursor == 0, let saved = checkpoint.sessions.first(where: { $0.address == address }) {
                    let value = try await offMain { try JSONDecoder().decode(SessionTimeline.self, from: saved.state) }
                    guard value.cursor == saved.cursor else { throw ClientStateError.invalidStorage }
                    guard epoch == generation else { return }
                    if value.hasEarlier == nil && value.cursor > 0 {
                        // Legacy checkpoint saved before reverse-pagination bounds were persisted:
                        // keep cached messages visible as a warm placeholder while `tail: true`
                        // recovers authoritative `hasEarlier` / `oldestSeq` without flashing blank.
                        for message in value.messages where message["type"]?.string == "assistant" {
                            if let id = message["id"]?.string, !id.isEmpty {
                                knownAssistantIDs.insert(id)
                            }
                        }
                        displayed = value.messages
                    } else {
                        install(value, live: nil)
                        let restoredHasEarlier = value.hasEarlier == true && (value.earliestSeq ?? 0) > 1
                        earliestSeq = restoredHasEarlier ? value.earliestSeq : nil
                        hasEarlierHistory = restoredHasEarlier
                        if restoredHasEarlier {
                            startBackfillEarlier(generation: generation)
                        }
                    }
                } else if displayed.isEmpty,
                          let fallback = checkpoint.sessions.last(where: {
                              $0.address.hostID == address.hostID && $0.address.sessionID == address.sessionID
                          }),
                          let value = try? await offMain({ try JSONDecoder().decode(SessionTimeline.self, from: fallback.state) }),
                          !value.messages.isEmpty,
                          epoch == generation {
                    // When the host runtime restarted, show the previous cached transcript
                    // immediately as a warm placeholder while `tail: true` fetches fresh events.
                    for message in value.messages where message["type"]?.string == "assistant" {
                        if let id = message["id"]?.string, !id.isEmpty {
                            knownAssistantIDs.insert(id)
                        }
                    }
                    displayed = value.messages
                }
                if draftRevision == revision && draftRevision == 0 {
                    draft = checkpoint.drafts.first(where: { $0.address == address })?.text
                        ?? checkpoint.drafts.last(where: { $0.address.hostID == address.hostID && $0.address.sessionID == address.sessionID })?.text
                        ?? draft
                }
                var transientFailures = 0
                while !Task.isCancelled, epoch == generation, client.ready {
                    do {
                        let requestingTail = timeline.cursor == 0
                        var reqPayload: [String: JSONValue] = [
                            "after": .number(Double(timeline.cursor)),
                            "limit": .number(100),
                            "waitMs": .number(10_000),
                        ]
                        if requestingTail {
                            reqPayload["tail"] = .bool(true)
                        }
                        let page = try await client.request(.sessionEvents, sessionID: summary.id, payload: .object(reqPayload))
                        try Task.checkCancellation()
                        guard epoch == generation else { return }
                        transientFailures = 0
                        if self.error != nil { self.error = nil }
                        let projection = try LiveSessionProjection(page["live"])
                        let base = timeline
                        let sessionID = summary.id
                        let merged = try await offMain {
                            var value = base
                            try value.apply(page, sessionID: sessionID)
                            return value
                        }
                        guard epoch == generation else { return }
                        let moreForward = page["hasMore"]?.bool == true
                        if !initialHistoryLoaded && moreForward {
                            // Legacy hosts that ignore `tail: true` replay forward from seq 1.
                            // Accumulate catch-up pages before installing so the user lands
                            // straight on the latest messages instead of watching oldest pages flash by.
                            timeline = merged
                            loading = true
                            continue
                        }
                        let liveMsgID = page["live"]?["messageID"]?.string
                        let liveRev = page["live"]?["revision"]?.number.map { Int64($0) }
                        let pageCursor = page["cursor"]?.number.map { Int64($0) }

                        // When a terminal pane transitions between an AI transcript (agy/claude)
                        // and raw terminal screen (`mtty_screen_<paneID>`), reset the timeline
                        // and immediately refetch from cursor 0 so `exit` or launching an AI
                        // updates without waiting for a manual session switch.
                        let switchedToTerminalScreen = isTerminalSession && base.cursor > 0 && (
                            (liveMsgID?.hasPrefix("mtty_screen_") == true &&
                                !merged.messages.contains(where: { $0["id"]?.string == liveMsgID }))
                            || (pageCursor != nil && pageCursor! < base.cursor && merged.cursor == base.cursor)
                        )
                        let switchedFromTerminalScreen = isTerminalSession &&
                            base.messages.contains(where: { $0["id"]?.string?.hasPrefix("mtty_screen_") == true }) &&
                            (merged.messages.contains(where: { ($0["id"]?.string?.hasPrefix("mtty_screen_") ?? false) == false })
                             || (liveMsgID != nil && !(liveMsgID?.hasPrefix("mtty_screen_") ?? false)))
                        if switchedToTerminalScreen || switchedFromTerminalScreen {
                            timeline = SessionTimeline()
                            earliestSeq = nil
                            hasEarlierHistory = false
                            lastLiveRevision = nil
                            lastLiveMessageID = liveMsgID
                            outbox.removeAll { $0.status == .accepted }
                            loading = true
                            continue
                        }

                        let liveChanged = liveRev != nil && liveRev != lastLiveRevision
                        lastLiveRevision = liveRev
                        lastLiveMessageID = liveMsgID
                        let inTerminalScreen = isTerminalScreenTimeline(messages: merged.messages, liveMessageID: liveMsgID)
                        var boundedMerged = merged
                        var shouldStartBackfill = false
                        if requestingTail,
                           page["hasEarlier"]?.bool == true,
                           let oldest = page["oldestSeq"]?.number,
                           oldest > 1 {
                            let oldestSeq = Int64(oldest)
                            boundedMerged.setHistoryBounds(hasEarlier: true, earliestSeq: oldestSeq)
                            earliestSeq = oldestSeq
                            hasEarlierHistory = true
                            shouldStartBackfill = true
                        } else if requestingTail || (!initialHistoryLoaded && !moreForward && boundedMerged.hasEarlier == nil) {
                            boundedMerged.setHistoryBounds(hasEarlier: false, earliestSeq: nil)
                            earliestSeq = nil
                            hasEarlierHistory = false
                        }
                        install(boundedMerged, live: projection, terminalScreenUpdated: inTerminalScreen && liveChanged)
                        loading = moreForward
                        if !loading { initialHistoryLoaded = true }
                        if shouldStartBackfill {
                            startBackfillEarlier(generation: generation)
                        }
                        if boundedMerged.cursor != base.cursor
                            || boundedMerged.hasEarlier != base.hasEarlier
                            || boundedMerged.earliestSeq != base.earliestSeq {
                            enqueueCheckpoint(boundedMerged)
                        }
                        if !loading {
                            let value = try await client.request(.sessionPending, sessionID: summary.id)
                            guard epoch == generation else { return }
                            pending = filteringAnsweredQuestions(from: value)
                            reconcileSlashOutbox(with: pending)
                            if pending["execution"]?["type"]?.string != "running",
                               let failMsg = pending["lastError"]?["message"]?.string,
                               !failMsg.isEmpty {
                                let failSeq = Int64(pending["lastError"]?["seq"]?.number ?? 0)
                                if failSeq > lastSurfacedFailureSeq {
                                    lastSurfacedFailureSeq = failSeq
                                    self.error = failMsg
                                }
                            }
                            emitTaskNotificationsIfNeeded()
                        }
                    } catch is CancellationError {
                        throw CancellationError()
                    } catch {
                        guard epoch == generation, client.ready else { throw error }
                        transientFailures += 1
                        if transientFailures >= 3 { throw error }
                        try await Task.sleep(for: .seconds(transientFailures))
                    }
                }
                if checkpointDirty { await flushCheckpoint() }
            } catch is CancellationError {
                if checkpointDirty { await flushCheckpoint() }
            } catch {
                if epoch == generation, client.ready {
                    install(timeline, live: nil)
                    self.error = userMessage(error)
                }
            }
        }
    }

    private func latestAssistantPreview() -> String? {
        for message in displayed.reversed() {
            let isAssistant = message["type"]?.string == "assistant"
                || message["info"]?["role"]?.string == "assistant"
            guard isAssistant else { continue }
            let parts = message["content"]?.array ?? message["parts"]?.array ?? []
            let fromParts = parts
                .filter { $0["type"]?.string == "text" }
                .compactMap { $0["text"]?.string }
                .joined(separator: "\n")
                .trimmingCharacters(in: .whitespacesAndNewlines)
            if !fromParts.isEmpty { return fromParts }
            if let direct = message["text"]?.string?.trimmingCharacters(in: .whitespacesAndNewlines),
               !direct.isEmpty {
                return direct
            }
        }
        return nil
    }

    private func emitTaskNotificationsIfNeeded() {
        let executionType = pending["execution"]?["type"]?.string
        let isRunning = executionType == "running"
        let permissions = pending["permissions"]?.array ?? []
        let questions = pending["questions"]?.array ?? []
        guard let hostRecord = client?.record else {
            if executionType != nil {
                wasRunning = isRunning
            }
            return
        }
        if let permID = permissions.first?["id"]?.string, !permID.isEmpty, permID != lastNotifiedPermissionID {
            lastNotifiedPermissionID = permID
            if initialHistoryLoaded {
                AppNotifications.shared.notifyRemoteTaskEvent(
                    hostID: hostRecord.id,
                    hostLabel: hostRecord.host.label,
                    sessionID: summary.id,
                    sessionTitle: summary.title,
                    kind: .approval
                )
            }
        } else if permissions.isEmpty {
            lastNotifiedPermissionID = nil
        }
        if let qID = questions.first?["id"]?.string, !qID.isEmpty, qID != lastNotifiedQuestionID {
            lastNotifiedQuestionID = qID
            if initialHistoryLoaded {
                AppNotifications.shared.notifyRemoteTaskEvent(
                    hostID: hostRecord.id,
                    hostLabel: hostRecord.host.label,
                    sessionID: summary.id,
                    sessionTitle: summary.title,
                    kind: .question
                )
            }
        } else if questions.isEmpty {
            lastNotifiedQuestionID = nil
        }
        if executionType != nil {
            if wasRunning && !isRunning && initialHistoryLoaded && error == nil && permissions.isEmpty && questions.isEmpty {
                AppNotifications.shared.notifyRemoteTaskEvent(
                    hostID: hostRecord.id,
                    hostLabel: hostRecord.host.label,
                    sessionID: summary.id,
                    sessionTitle: summary.title,
                    kind: .completed(preview: latestAssistantPreview())
                )
            }
            wasRunning = isRunning
        }
    }

    /// Loads one bounded earlier history page (`before: earliestSeq`) on demand
    /// without bumping `revision` (so SwiftUI `List` never races `scrollTo(bottomID)`
    /// against index-0 prepends, which caused blank white viewports).
    @discardableResult
    func loadEarlier() async -> Bool {
        await fetchOneEarlierPage(generation: epoch)
    }

    /// Gently prefetches at most one earlier page only when the initial tail slice
    /// contained very few visible messages (for instance after heavy tool calls).
    /// Deeper history loads cleanly on demand via `loadEarlier()` to avoid
    /// continuous index-0 prepends destabilizing SwiftUI's `LazyVStack`.
    private func startBackfillEarlier(generation: Int) {
        backfill?.cancel()
        guard displayed.count < 24 else { return }
        backfill = Task { [weak self] in
            guard let self else { return }
            defer {
                if self.epoch == generation {
                    self.backfill = nil
                }
            }
            try? await Task.sleep(for: .milliseconds(250))
            guard !Task.isCancelled, self.epoch == generation else { return }
            while self.isUserDragging, !Task.isCancelled, self.epoch == generation {
                try? await Task.sleep(for: .milliseconds(120))
            }
            guard !Task.isCancelled, self.epoch == generation else { return }
            await self.fetchOneEarlierPage(generation: generation)
        }
    }

    @discardableResult
    private func fetchOneEarlierPage(generation: Int) async -> Bool {
        guard !loadingEarlier,
              epoch == generation,
              let client = self.client,
              client.ready,
              hasEarlierHistory,
              let before = earliestSeq,
              before > 1 else {
            return false
        }
        loadingEarlier = true
        defer {
            if epoch == generation {
                loadingEarlier = false
            }
        }
        do {
            let page = try await client.request(.sessionEvents, sessionID: summary.id, payload: .object([
                "before": .number(Double(before)),
                "limit": .number(100),
            ]))
            try Task.checkCancellation()
            guard epoch == generation else { return false }
            let sessionID = summary.id
            let current = timeline
            let updated = try await offMain {
                var value = current
                try value.prependEarlier(page, sessionID: sessionID)
                return value
            }
            guard epoch == generation else { return false }
            while isUserDragging, !Task.isCancelled, epoch == generation {
                try await Task.sleep(for: .milliseconds(120))
            }
            try Task.checkCancellation()
            guard epoch == generation else { return false }
            // Re-apply onto the freshest timeline if live polling advanced while off-main.
            var finalTimeline = timeline
            if finalTimeline.cursor != current.cursor || finalTimeline.messages.count != current.messages.count {
                try finalTimeline.prependEarlier(page, sessionID: sessionID)
            } else {
                finalTimeline = updated
            }
            // Mark prepended assistant IDs as already known so older history never animates.
            for message in finalTimeline.messages where message["type"]?.string == "assistant" {
                if let id = message["id"]?.string, !id.isEmpty {
                    knownAssistantIDs.insert(id)
                }
            }
            let nextHasEarlier: Bool
            let nextEarliestSeq: Int64?
            if page["hasEarlier"]?.bool == true,
               let nextOldest = page["oldestSeq"]?.number,
               Int64(nextOldest) < before,
               nextOldest > 1 {
                nextHasEarlier = true
                nextEarliestSeq = Int64(nextOldest)
            } else {
                nextHasEarlier = false
                nextEarliestSeq = nil
            }
            finalTimeline.setHistoryBounds(hasEarlier: nextHasEarlier, earliestSeq: nextEarliestSeq)
            install(finalTimeline, live: live, bumpRevision: false)
            earliestSeq = nextEarliestSeq
            hasEarlierHistory = nextHasEarlier
            enqueueCheckpoint(finalTimeline)
            return true
        } catch {
            // Leave latest messages live on transient earlier-page failures.
            return false
        }
    }

    /// Checkpoint writes coalesce: the newest state lands at most every few
    /// seconds, pause/drain flush the tail, and a crash after a skipped write
    /// only re-downloads those events from the saved cursor.
    private func enqueueCheckpoint(_ value: SessionTimeline) {
        checkpointDirty = true
        guard Date().timeIntervalSince(checkpointSavedAt) >= 5 else { return }
        checkpointSavedAt = Date()
        checkpointDirty = false
        let address = address
        let previous = checkpointTail
        checkpointTail = Task {
            await previous?.value
            await writeCheckpoint(value, address: address)
        }
    }

    func flushCheckpoint() async {
        await checkpointTail?.value
        guard checkpointDirty else { return }
        checkpointDirty = false
        checkpointSavedAt = Date()
        let value = timeline
        let address = address
        let previous = checkpointTail
        checkpointTail = Task {
            await previous?.value
            await writeCheckpoint(value, address: address)
        }
        await checkpointTail?.value
    }

    private func writeCheckpoint(_ value: SessionTimeline, address: SessionAddress) async {
        guard let client else { return }
        do {
            let state = try await offMain { try JSONEncoder().encode(value) }
            try await client.store.save(
                SessionCheckpoint(address: address, state: state, cursor: value.cursor),
                allowReset: isTerminalSession
            )
        } catch ClientStateError.staleCursor {
            // Terminal panes can reset seq when switching between transcript and live screen modes.
        } catch { self.error = userMessage(error) }
    }

    func edit(_ text: String) {
        guard let client else { return }
        draftRevision += 1
        draft = text
        draftTail?.cancel()
        let captured = Draft(address: address, text: text)
        draftTail = Task {
            // Persist empty-draft clears immediately (e.g. right after Send) so
            // switching sessions within 400ms never leaves the sent text on disk.
            if !text.isEmpty {
                try? await Task.sleep(for: .milliseconds(400))
                guard !Task.isCancelled else { return }
            }
            do { try await client.store.save(captured) }
            catch { self.error = userMessage(error) }
        }
    }

    func flushDraft() async {
        await draftTail?.value
    }

    func send(queue: Bool, immediate: Bool = false, attachments: [ComposerAttachment] = []) async {
        guard client != nil,
              !draft.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || !attachments.isEmpty
        else { return }
        let text = draft
        let trimmedText = text.trimmingCharacters(in: .whitespacesAndNewlines)
        let baseline = totalUserCount(in: timeline.messages)
        let displayText = trimmedText.isEmpty
            ? attachments.map(\.name).joined(separator: ", ")
            : (trimmedText.hasPrefix("/") ? trimmedText : text)
        let item = OutboxPrompt(id: UUID(), text: displayText, queued: queue, immediate: immediate, attachments: attachments, status: .sending,
                                detail: nil, retryable: false, baselineUserCount: baseline)
        outbox.append(item)
        // The bubble is the acknowledgement; keeping the draft beside it would
        // make one message look like two.
        if draft == text { edit("") }
        await submit(item, retrying: false)
    }

    @discardableResult
    func triggerImmediateSend() async -> Bool {
        guard let client, client.ready else { return false }
        error = nil
        do {
            _ = try await client.mutate(
                .sessionPrompt,
                kind: .prompt,
                target: OperationTarget(session: address),
                payload: .object([
                    "text": .string(""),
                    "delivery": .string("immediate"),
                ])
            )
            return true
        } catch {
            self.error = userMessage(error)
            return false
        }
    }

    func retry(_ item: OutboxPrompt) async {
        guard item.retryable, let index = outbox.firstIndex(where: { $0.id == item.id }) else { return }
        let prior = client?.operations.first(where: { $0.id == item.id })
        let needsFreshID = prior.map { op in
            [.rejected, .expired, .completed, .accepted].contains(op.status)
                || op.target != OperationTarget(session: address)
        } ?? false
        if needsFreshID {
            let current = outbox[index]
            let fresh = OutboxPrompt(
                id: UUID(),
                text: current.text,
                queued: current.queued,
                immediate: current.immediate,
                attachments: current.attachments,
                status: .sending,
                detail: nil,
                retryable: false,
                retryOnReconnect: false,
                uploadedPaths: current.uploadedPaths,
                baselineUserCount: current.baselineUserCount
            )
            outbox[index] = fresh
            error = nil
            await submit(fresh, retrying: false)
            return
        }
        outbox[index].status = .sending
        outbox[index].detail = nil
        error = nil
        await submit(outbox[index], retrying: prior != nil)
    }

    /// An uncertain admission is reconciled by operation id; it is never
    /// retransmitted automatically because the host may already own it.
    func reconcile(_ item: OutboxPrompt) async {
        guard let client else { return }
        await client.reconcileOperations()
        if let operation = client.operations.first(where: { $0.id == item.id }),
           [.accepted, .completed, .rejected, .expired].contains(operation.status) {
            outbox.removeAll { $0.id == item.id }
            cleanupTemporaryFiles(in: item.attachments)
        }
    }

    func dismissOutbox(_ id: UUID) {
        let removed = outbox.filter { $0.id == id }
        outbox.removeAll { $0.id == id }
        for item in removed {
            cleanupTemporaryFiles(in: item.attachments)
        }
        if outbox.allSatisfy({ $0.status == .sending }) { error = nil }
    }

    private func cleanupTemporaryFiles(in attachments: [ComposerAttachment]) {
        for attachment in attachments where attachment.isTemporaryFile {
            if let url = attachment.fileURL {
                try? FileManager.default.removeItem(at: url)
            }
        }
    }

    private func sendUploadChunk(
        uploadID: String,
        attachment: ComposerAttachment,
        offset: Int64,
        bytes: Data,
        total: Int64,
        done: Bool,
        client: HostClient,
        outboxID: UUID
    ) async throws -> JSONValue {
        let payload: JSONValue = .object([
            "uploadID": .string(uploadID),
            "name": .string(attachment.name),
            "mimeType": .string(attachment.mimeType),
            "offset": .number(Double(offset)),
            "totalBytes": .number(Double(total)),
            "data": .string(bytes.base64EncodedString()),
            "done": .bool(done),
        ])
        for attempt in 0..<5 {
            do {
                return try await client.request(
                    .sessionUpload,
                    sessionID: summary.id,
                    operationID: UUID(),
                    payload: payload
                )
            } catch RemoteRPCError.timeout where attempt < 4 && client.ready {
                if let idx = outbox.firstIndex(where: { $0.id == outboxID }) {
                    outbox[idx].detail = "网络较慢，正在重试上传 \(attachment.name) (\(attempt + 2)/5)…"
                }
                let backoff = [2, 3, 5, 8][min(attempt, 3)]
                try await Task.sleep(for: .seconds(backoff))
            } catch RemoteRPCError.overloaded where attempt < 4 && client.ready {
                // Retry briefly if concurrent polling temporarily filled the 8-request window.
                try await Task.sleep(for: .milliseconds((attempt + 1) * 500))
            } catch RemoteRPCError.disconnected where attempt < 4 {
                if let idx = outbox.firstIndex(where: { $0.id == outboxID }) {
                    outbox[idx].detail = "连接中断，等待重连后续传 \(attachment.name)…"
                }
                let deadline = Date().addingTimeInterval(20)
                while !client.ready && Date() < deadline {
                    try Task.checkCancellation()
                    try await Task.sleep(for: .milliseconds(500))
                }
                guard client.ready else { throw RemoteRPCError.disconnected }
            }
        }
        throw RemoteRPCError.timeout
    }

    private func reportUploadProgress(outboxID: UUID, name: String, uploaded: Int64, total: Int64, done: Bool, direct: Bool = false) {
        let percent = total > 0 ? min(100, Int((Double(uploaded) / Double(total)) * 100)) : 0
        if let idx = outbox.firstIndex(where: { $0.id == outboxID }) {
            let prefix = direct ? "局域网高速上传" : "正在上传"
            outbox[idx].detail = done ? nil : "\(prefix) \(name) (\(percent)%)…"
        }
    }

    private func probeReachableLANURL(_ rawURLs: [String]) async -> URL? {
        let candidates: [(upload: URL, health: URL)] = rawURLs.compactMap { raw in
            guard let upload = URL(string: raw),
                  var components = URLComponents(url: upload, resolvingAgainstBaseURL: false)
            else { return nil }
            components.path = "/health"
            components.query = nil
            guard let health = components.url else { return nil }
            return (upload, health)
        }
        guard !candidates.isEmpty else { return nil }
        let config = URLSessionConfiguration.ephemeral
        config.timeoutIntervalForRequest = 0.8
        config.timeoutIntervalForResource = 1.0
        config.waitsForConnectivity = false
        let session = URLSession(configuration: config)
        defer { session.invalidateAndCancel() }
        return await withTaskGroup(of: URL?.self) { group in
            for pair in candidates {
                group.addTask {
                    var req = URLRequest(url: pair.health)
                    req.timeoutInterval = 0.8
                    guard let (_, response) = try? await session.data(for: req),
                          let http = response as? HTTPURLResponse,
                          http.statusCode == 200
                    else { return nil }
                    return pair.upload
                }
            }
            for await result in group {
                if let url = result {
                    group.cancelAll()
                    return url
                }
            }
            return nil
        }
    }

    private func directUploadForeground(
        attachment: ComposerAttachment,
        to url: URL,
        token: String
    ) async throws -> String {
        let bodyData: Data
        if let fileURL = attachment.fileURL {
            bodyData = try await Task.detached(priority: .userInitiated) {
                let scoped = fileURL.startAccessingSecurityScopedResource()
                defer { if scoped { fileURL.stopAccessingSecurityScopedResource() } }
                return try Data(contentsOf: fileURL)
            }.value
        } else {
            bodyData = attachment.data
        }
        let config = URLSessionConfiguration.ephemeral
        config.waitsForConnectivity = false
        config.timeoutIntervalForRequest = 10
        config.timeoutIntervalForResource = 30
        let session = URLSession(configuration: config)
        defer { session.invalidateAndCancel() }
        var request = URLRequest(url: url)
        request.httpMethod = "PUT"
        request.timeoutInterval = 15
        request.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization")
        request.setValue("application/octet-stream", forHTTPHeaderField: "Content-Type")
        let (data, response) = try await session.upload(for: request, from: bodyData)
        guard let http = response as? HTTPURLResponse,
              (200..<300).contains(http.statusCode),
              let json = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
              let path = json["path"] as? String, !path.isEmpty
        else {
            throw RemoteRPCError.malformed
        }
        return path
    }

    private func uploadChunked(_ attachment: ComposerAttachment, client: HostClient, outboxID: UUID) async throws -> String {
        let uploadID = "up_" + UUID().uuidString.replacingOccurrences(of: "-", with: "").lowercased()
        let total = attachment.byteSize
        guard total > 0 else { throw RemoteRPCError.malformed }
        reportUploadProgress(outboxID: outboxID, name: attachment.name, uploaded: 0, total: total, done: false)

        // Negotiate direct LAN streaming upload + optimal chunk size with the host.
        // Older hosts that do not recognize `mode: "init"` fall through cleanly.
        var negotiatedChunkSize = 64 * 1024
        if let initResult = try? await client.request(
            .sessionUpload,
            sessionID: summary.id,
            operationID: UUID(),
            payload: .object([
                "mode": .string("init"),
                "uploadID": .string(uploadID),
                "name": .string(attachment.name),
                "mimeType": .string(attachment.mimeType),
                "totalBytes": .number(Double(total)),
            ])
        ) {
            if let advertised = initResult["maxChunkBytes"]?.number {
                let bounded = Int(advertised)
                if bounded >= 16 * 1024 {
                    // Cap at 90 KiB (~120 KiB base64) so JSON metadata + long UTF-8 filenames
                    // always retain >8 KiB headroom beneath the 128 KiB secure-channel cap.
                    negotiatedChunkSize = min(bounded, 90 * 1024)
                }
            }
            if let rawURLs = initResult["directURLs"]?.array?.compactMap(\.string),
               !rawURLs.isEmpty,
               let token = initResult["token"]?.string, !token.isEmpty,
               let lanURL = await probeReachableLANURL(rawURLs) {
                let attachmentName = attachment.name
                do {
                    let saved: String
                    if total < 10 * 1024 * 1024 {
                        // Use a bounded ephemeral foreground session for photos/small files
                        // so nsurlsessiond background queueing can never stall an image send.
                        reportUploadProgress(outboxID: outboxID, name: attachmentName, uploaded: 0, total: total, done: false, direct: true)
                        saved = try await directUploadForeground(attachment: attachment, to: lanURL, token: token)
                    } else {
                        saved = try await BackgroundUploadManager.shared.upload(
                            attachment: attachment,
                            uploadID: uploadID,
                            to: lanURL,
                            token: token,
                            onProgress: { [weak self] sent, expected in
                                Task { @MainActor [weak self] in
                                    self?.reportUploadProgress(
                                        outboxID: outboxID,
                                        name: attachmentName,
                                        uploaded: sent,
                                        total: expected > 0 ? expected : total,
                                        done: false,
                                        direct: true
                                    )
                                }
                            }
                        )
                    }
                    reportUploadProgress(outboxID: outboxID, name: attachment.name, uploaded: total, total: total, done: true, direct: true)
                    return saved
                } catch is CancellationError {
                    throw CancellationError()
                } catch {
                    // Fall back to the encrypted WebSocket pipeline if LAN transfer fails.
                }
            }
        }

        // SecureChannel enforces a 128 KiB plaintext frame cap (180 KiB sealed);
        // 92 KiB raw -> ~123 KiB base64 JSON -> ~168 KiB sealed frame, pipelined 4 at a time.
        let chunkSize = negotiatedChunkSize
        var uploadedBytes: Int64 = 0

        // Send chunk 0 first so the host creates/truncates the destination file,
        // pipeline up to 4 middle chunks concurrently, then send the final chunk with `done: true`.
        let chunkCount = Int((total + Int64(chunkSize) - 1) / Int64(chunkSize))
        if let fileURL = attachment.fileURL {
            let scoped = fileURL.startAccessingSecurityScopedResource()
            defer { if scoped { fileURL.stopAccessingSecurityScopedResource() } }
            let handle = try FileHandle(forReadingFrom: fileURL)
            defer { try? handle.close() }
            guard let firstChunk = try handle.read(upToCount: chunkSize), !firstChunk.isEmpty else {
                throw RemoteRPCError.malformed
            }
            if chunkCount <= 1 || Int64(firstChunk.count) >= total {
                let response = try await sendUploadChunk(
                    uploadID: uploadID, attachment: attachment, offset: 0,
                    bytes: firstChunk, total: total, done: true, client: client, outboxID: outboxID
                )
                reportUploadProgress(outboxID: outboxID, name: attachment.name, uploaded: total, total: total, done: true)
                if let saved = response["path"]?.string { return saved }
                throw RemoteRPCError.malformed
            }
            let chunk0Start = CFAbsoluteTimeGetCurrent()
            _ = try await sendUploadChunk(
                uploadID: uploadID, attachment: attachment, offset: 0,
                bytes: firstChunk, total: total, done: false, client: client, outboxID: outboxID
            )
            let chunk0Duration = CFAbsoluteTimeGetCurrent() - chunk0Start
            let maxInFlight = chunk0Duration >= 3.0 ? 1 : 2
            uploadedBytes += Int64(firstChunk.count)
            reportUploadProgress(outboxID: outboxID, name: attachment.name, uploaded: uploadedBytes, total: total, done: false)

            var nextOffset = Int64(firstChunk.count)
            var finalSlice: (offset: Int64, bytes: Data)?
            try await withThrowingTaskGroup(of: Int64.self) { group in
                var inFlight = 0
                while nextOffset < total {
                    try Task.checkCancellation()
                    let chunk = try handle.read(upToCount: chunkSize) ?? Data()
                    if chunk.isEmpty { break }
                    let currentOffset = nextOffset
                    nextOffset += Int64(chunk.count)
                    if nextOffset >= total {
                        finalSlice = (currentOffset, chunk)
                        break
                    }
                    if inFlight >= maxInFlight, let completed = try await group.next() {
                        inFlight -= 1
                        uploadedBytes += completed
                        reportUploadProgress(outboxID: outboxID, name: attachment.name, uploaded: uploadedBytes, total: total, done: false)
                    }
                    inFlight += 1
                    group.addTask { @MainActor in
                        _ = try await self.sendUploadChunk(
                            uploadID: uploadID, attachment: attachment, offset: currentOffset,
                            bytes: chunk, total: total, done: false, client: client, outboxID: outboxID
                        )
                        return Int64(chunk.count)
                    }
                }
                for try await completed in group {
                    uploadedBytes += completed
                    reportUploadProgress(outboxID: outboxID, name: attachment.name, uploaded: uploadedBytes, total: total, done: false)
                }
            }
            guard let finalSlice else { throw RemoteRPCError.malformed }
            let response = try await sendUploadChunk(
                uploadID: uploadID, attachment: attachment, offset: finalSlice.offset,
                bytes: finalSlice.bytes, total: total, done: true, client: client, outboxID: outboxID
            )
            reportUploadProgress(outboxID: outboxID, name: attachment.name, uploaded: total, total: total, done: true)
            if let saved = response["path"]?.string { return saved }
            throw RemoteRPCError.malformed
        }

        let firstEnd = min(attachment.data.count, chunkSize)
        let firstChunk = attachment.data.subdata(in: 0..<firstEnd)
        if Int64(firstEnd) >= total {
            let response = try await sendUploadChunk(
                uploadID: uploadID, attachment: attachment, offset: 0,
                bytes: firstChunk, total: total, done: true, client: client, outboxID: outboxID
            )
            reportUploadProgress(outboxID: outboxID, name: attachment.name, uploaded: total, total: total, done: true)
            if let saved = response["path"]?.string { return saved }
            throw RemoteRPCError.malformed
        }
        let chunk0Start = CFAbsoluteTimeGetCurrent()
        _ = try await sendUploadChunk(
            uploadID: uploadID, attachment: attachment, offset: 0,
            bytes: firstChunk, total: total, done: false, client: client, outboxID: outboxID
        )
        let chunk0Duration = CFAbsoluteTimeGetCurrent() - chunk0Start
        let maxInFlight = chunk0Duration >= 3.0 ? 1 : 2
        uploadedBytes += Int64(firstChunk.count)
        reportUploadProgress(outboxID: outboxID, name: attachment.name, uploaded: uploadedBytes, total: total, done: false)

        var slices: [(offset: Int64, bytes: Data)] = []
        var cursor = firstEnd
        while cursor < attachment.data.count {
            let end = min(attachment.data.count, cursor + chunkSize)
            slices.append((Int64(cursor), attachment.data.subdata(in: cursor..<end)))
            cursor = end
        }
        guard let finalSlice = slices.popLast() else { throw RemoteRPCError.malformed }
        try await withThrowingTaskGroup(of: Int64.self) { group in
            var inFlight = 0
            for slice in slices {
                try Task.checkCancellation()
                if inFlight >= maxInFlight, let completed = try await group.next() {
                    inFlight -= 1
                    uploadedBytes += completed
                    reportUploadProgress(outboxID: outboxID, name: attachment.name, uploaded: uploadedBytes, total: total, done: false)
                }
                inFlight += 1
                group.addTask { @MainActor in
                    _ = try await self.sendUploadChunk(
                        uploadID: uploadID, attachment: attachment, offset: slice.offset,
                        bytes: slice.bytes, total: total, done: false, client: client, outboxID: outboxID
                    )
                    return Int64(slice.bytes.count)
                }
            }
            for try await completed in group {
                uploadedBytes += completed
                reportUploadProgress(outboxID: outboxID, name: attachment.name, uploaded: uploadedBytes, total: total, done: false)
            }
        }
        let response = try await sendUploadChunk(
            uploadID: uploadID, attachment: attachment, offset: finalSlice.offset,
            bytes: finalSlice.bytes, total: total, done: true, client: client, outboxID: outboxID
        )
        reportUploadProgress(outboxID: outboxID, name: attachment.name, uploaded: total, total: total, done: true)
        if let saved = response["path"]?.string { return saved }
        throw RemoteRPCError.malformed
    }

    private func submit(_ item: OutboxPrompt, retrying: Bool) async {
        guard let client else { return }
        if !client.ready {
            if let index = outbox.firstIndex(where: { $0.id == item.id }) {
                outbox[index].status = .sending
                outbox[index].retryable = true
                outbox[index].retryOnReconnect = true
                outbox[index].detail = "等待连接后自动发送…"
            }
            return
        }
        client.beginSend()
        defer { client.endSend() }
        let inlineLimit = client.capabilities.maxAttachmentBytes ?? 256 * 1024
        let uploadLimit: Int64 = Int64(client.capabilities.maxUploadBytes ?? (2 * 1024 * 1024 * 1024))
        var promptText = item.text
        var inlineAttachments: [JSONValue] = []
        var uploadCompleted = false

        do {
            let currentUploaded = outbox.first(where: { $0.id == item.id })?.uploadedPaths ?? item.uploadedPaths
            if !item.attachments.isEmpty {
                if !currentUploaded.isEmpty {
                    let notes = currentUploaded.map { "[附件已保存到电脑: \($0)]" }.joined(separator: "\n")
                    promptText = promptText.isEmpty ? notes : "\(promptText)\n\(notes)"
                } else {
                    let totalBytes = item.attachments.reduce(Int64(0)) { $0 + $1.byteSize }
                    guard totalBytes <= uploadLimit else {
                        if let index = outbox.firstIndex(where: { $0.id == item.id }) {
                            outbox[index].status = .failed
                            outbox[index].retryable = false
                            outbox[index].retryOnReconnect = false
                            outbox[index].detail = "附件超过 2GB 上限"
                            self.error = "附件超过 2GB 上限"
                        }
                        return
                    }
                    let canSendInline = item.attachments.allSatisfy { $0.fileURL == nil && $0.mimeType.hasPrefix("image/") }
                        && item.attachments.reduce(0) { $0 + $1.data.base64EncodedString().utf8.count } <= min(inlineLimit, 80 * 1024)
                    if canSendInline {
                        inlineAttachments = item.attachments.map { attachment in
                            .object([
                                "type": .string("image"),
                                "name": .string(attachment.name),
                                "mimeType": .string(attachment.mimeType),
                                "data": .string(attachment.data.base64EncodedString()),
                            ])
                        }
                    } else {
                        var savedPaths: [String] = []
                        for attachment in item.attachments {
                            let path = try await uploadChunked(attachment, client: client, outboxID: item.id)
                            client.seedUploadedFileCache(
                                remotePath: path,
                                name: attachment.name,
                                mimeType: attachment.mimeType,
                                data: attachment.data,
                                fileURL: attachment.fileURL
                            )
                            savedPaths.append(path)
                        }
                        if let index = outbox.firstIndex(where: { $0.id == item.id }) {
                            outbox[index].uploadedPaths = savedPaths
                        }
                        cleanupTemporaryFiles(in: item.attachments)
                        let notes = savedPaths.map { "[附件已保存到电脑: \($0)]" }.joined(separator: "\n")
                        promptText = promptText.isEmpty ? notes : "\(promptText)\n\(notes)"
                    }
                }
            }
            if !client.ready {
                if let index = outbox.firstIndex(where: { $0.id == item.id }) {
                    outbox[index].status = .sending
                    outbox[index].retryable = true
                    outbox[index].retryOnReconnect = true
                    outbox[index].detail = "文件已上传，等待重连发送…"
                }
                return
            }
            uploadCompleted = true
            var payload: [String: JSONValue] = [
                "text": .string(promptText),
                "delivery": .string(item.immediate ? "immediate" : (item.queued ? "queue" : "steer")),
            ]
            if !inlineAttachments.isEmpty {
                payload["attachments"] = .array(inlineAttachments)
            }
            _ = try await client.mutate(.sessionPrompt, kind: .prompt,
                target: OperationTarget(session: address),
                payload: .object(payload),
                operationID: item.id, retrying: retrying)
            if item.queued {
                queuedPrompts.append(QueuedPrompt(id: item.id, text: item.text, at: Date()))
                outbox.removeAll { $0.id == item.id }
            } else if let index = outbox.firstIndex(where: { $0.id == item.id }) {
                outbox[index].status = .accepted
                outbox[index].retryOnReconnect = false
                outbox[index].detail = nil
                reconcileAcceptedOutbox(in: timeline.messages)
                if isTerminalCommand(item.text) || isTerminalSession {
                    probePendingAfterSlashCommand()
                }
            }
            error = nil
        } catch {
            guard let index = outbox.firstIndex(where: { $0.id == item.id }) else { return }
            let waitingForReconnect: Bool
            if !uploadCompleted && !client.ready {
                if case RemoteRPCError.disconnected = error { waitingForReconnect = true }
                else if case RemoteRPCError.timeout = error { waitingForReconnect = true }
                else if error is URLError { waitingForReconnect = true }
                else { waitingForReconnect = false }
            } else {
                waitingForReconnect = false
            }
            if waitingForReconnect {
                outbox[index].status = .sending
                outbox[index].retryable = true
                outbox[index].retryOnReconnect = true
                outbox[index].detail = "等待重连后继续发送…"
                return
            }
            let uncertain: Bool
            let retryable: Bool
            if case RemoteRPCError.rejected(let code) = error {
                uncertain = code == "uncertain"
                retryable = false
            } else {
                uncertain = false
                retryable = true
            }
            outbox[index].status = uncertain ? .uncertain : .failed
            outbox[index].retryable = retryable
            outbox[index].retryOnReconnect = false
            outbox[index].detail = userMessage(error)
            self.error = userMessage(error)
        }
    }

    func refresh() async {
        guard viewers > 0, client?.ready == true else { return }
        error = nil
        client?.error = nil
        let previous = poll
        pause()
        await previous?.value
        resume()
    }

    @discardableResult
    func command(_ method: RemoteMethod, kind: OperationKind, payload: JSONValue) async -> Bool {
        guard let client else { return false }
        error = nil
        do {
            _ = try await client.mutate(method, kind: kind, target: OperationTarget(session: address), payload: payload)
            return true
        } catch { self.error = userMessage(error); return false }
    }

    func loadDiff() async {
        do { diff = try await client?.request(.sessionDiff, sessionID: summary.id) }
        catch { self.error = userMessage(error) }
    }
}

private func publicKey(_ key: P256.Signing.PrivateKey) -> String {
    key.publicKey.x963Representation.base64EncodedString().replacingOccurrences(of: "+", with: "-")
        .replacingOccurrences(of: "/", with: "_").replacingOccurrences(of: "=", with: "")
}
/// Runs pure CPU work (timeline apply, checkpoint JSON encode/decode) off the
/// main actor; arguments and results are Sendable values.
private func offMain<T: Sendable>(_ work: @escaping @Sendable () throws -> T) async throws -> T {
    try await Task.detached(priority: .userInitiated) { try work() }.value
}
private func operationStatus(_ value: String?) -> OperationStatus? {
    switch value { case "accepted": .accepted; case "completed": .completed; case "rejected": .rejected; case "outcome_unknown": .outcomeUnknown; default: nil }
}
func userMessage(_ error: Error) -> String {
    if error is PairingError { return "配对未完成或授权结果待核对，请在电脑上检查设备状态" }
    if let stateError = error as? ClientStateError {
        switch stateError {
        case .operationConflict, .invalidTransition: return "上一条操作状态已变更，请重新发送或删除后重试"
        case .limitExceeded: return "本地缓存记录已达上限，请重试或重新进入会话"
        case .staleCursor: return "会话进度已重置，请刷新会话"
        case .scopeMismatch, .incompatibleCheckpoint: return "本地授权状态已更新，请重新连接主机"
        default: return "设备数据无法读取或保存，请解锁设备后重试"
        }
    }
    if error is RemoteConnectionError { return "授权或协议需要核对，请检查电脑上的设备接入状态" }
    if case RemoteRPCError.rejected(let code) = error {
        return code == "uncertain" ? "操作结果待核对，不会自动重新发送" : "状态或授权已更新，请刷新后再试"
    }
    return "连接暂时不可用，已保留输入，请重新连接后核对结果"
}

@MainActor
private final class OAuthPresentationAnchor: NSObject, ASWebAuthenticationPresentationContextProviding {
    static let shared = OAuthPresentationAnchor()
    var activeSession: ASWebAuthenticationSession?
    func presentationAnchor(for session: ASWebAuthenticationSession) -> ASPresentationAnchor {
        let scenes = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }
        let active = scenes.first { $0.activationState == .foregroundActive } ?? scenes.first
        return active?.windows.first { $0.isKeyWindow }
            ?? active?.windows.first
            ?? scenes.flatMap(\.windows).first
            ?? ASPresentationAnchor()
    }
}

/// System-managed `URLSessionConfiguration.background` uploader used for direct
/// LAN transfers so large videos keep uploading via `nsurlsessiond` even after
/// the app is backgrounded or the screen is locked.
final class BackgroundUploadManager: NSObject, URLSessionTaskDelegate, URLSessionDataDelegate, @unchecked Sendable {
    static let shared = BackgroundUploadManager()
    static let sessionIdentifier = "dev.miao.remote.bg-upload"

    private struct Entry {
        let continuation: CheckedContinuation<String, Error>
        let stagedURL: URL
        let onProgress: @Sendable (Int64, Int64) -> Void
        var lastActivityAt: Date
    }

    private let lock = NSLock()
    private var entries: [Int: Entry] = [:]
    private var buffers: [Int: Data] = [:]
    @MainActor private var completionHandlers: [String: () -> Void] = [:]
    private lazy var session: URLSession = {
        let config = URLSessionConfiguration.background(withIdentifier: Self.sessionIdentifier)
        config.isDiscretionary = false
        config.sessionSendsLaunchEvents = true
        config.waitsForConnectivity = false
        config.timeoutIntervalForRequest = 30
        config.timeoutIntervalForResource = 3600
        let queue = OperationQueue()
        queue.maxConcurrentOperationCount = 1
        return URLSession(configuration: config, delegate: self, delegateQueue: queue)
    }()

    @MainActor
    func handleBackgroundEvents(identifier: String, completionHandler: @escaping () -> Void) {
        guard identifier == Self.sessionIdentifier else {
            completionHandler()
            return
        }
        completionHandlers[identifier] = completionHandler
        _ = session
    }

    @MainActor
    private func finishBackgroundEvents(identifier: String) {
        guard let handler = completionHandlers.removeValue(forKey: identifier) else { return }
        handler()
    }

    func upload(
        attachment: ComposerAttachment,
        uploadID: String,
        to url: URL,
        token: String,
        onProgress: @escaping @Sendable (Int64, Int64) -> Void
    ) async throws -> String {
        let stagedURL = try await Self.stageFile(attachment: attachment, uploadID: uploadID)
        var request = URLRequest(url: url)
        request.httpMethod = "PUT"
        request.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization")
        request.setValue("application/octet-stream", forHTTPHeaderField: "Content-Type")
        let task = session.uploadTask(with: request, fromFile: stagedURL)
        let taskID = task.taskIdentifier
        let watchdog = Task { [weak self] in
            while !Task.isCancelled {
                try? await Task.sleep(for: .seconds(5))
                if Task.isCancelled { return }
                guard let self else { return }
                if self.isStalled(taskID: taskID, maxIdleSeconds: 25) {
                    task.cancel()
                    return
                }
            }
        }
        defer { watchdog.cancel() }
        return try await withTaskCancellationHandler {
            try await withCheckedThrowingContinuation { continuation in
                lock.lock()
                entries[taskID] = Entry(
                    continuation: continuation,
                    stagedURL: stagedURL,
                    onProgress: onProgress,
                    lastActivityAt: Date()
                )
                buffers[taskID] = Data()
                lock.unlock()
                task.resume()
            }
        } onCancel: {
            task.cancel()
        }
    }

    private func isStalled(taskID: Int, maxIdleSeconds: TimeInterval) -> Bool {
        lock.lock()
        defer { lock.unlock() }
        guard let entry = entries[taskID] else { return false }
        return Date().timeIntervalSince(entry.lastActivityAt) >= maxIdleSeconds
    }

    private static func stageFile(attachment: ComposerAttachment, uploadID: String) async throws -> URL {
        try await Task.detached(priority: .userInitiated) {
            let caches = FileManager.default.urls(for: .cachesDirectory, in: .userDomainMask)[0]
            let dir = caches.appendingPathComponent("PendingUploads", isDirectory: true)
            try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
            let dest = dir.appendingPathComponent("\(uploadID)-\(UUID().uuidString).bin")
            if FileManager.default.fileExists(atPath: dest.path) {
                try? FileManager.default.removeItem(at: dest)
            }
            if let sourceURL = attachment.fileURL {
                let scoped = sourceURL.startAccessingSecurityScopedResource()
                defer { if scoped { sourceURL.stopAccessingSecurityScopedResource() } }
                try FileManager.default.copyItem(at: sourceURL, to: dest)
            } else {
                try attachment.data.write(to: dest, options: .atomic)
            }
            return dest
        }.value
    }

    func urlSession(
        _ session: URLSession,
        task: URLSessionTask,
        didSendBodyData bytesSent: Int64,
        totalBytesSent: Int64,
        totalBytesExpectedToSend: Int64
    ) {
        lock.lock()
        entries[task.taskIdentifier]?.lastActivityAt = Date()
        let callback = entries[task.taskIdentifier]?.onProgress
        lock.unlock()
        callback?(totalBytesSent, totalBytesExpectedToSend)
    }

    func urlSession(_ session: URLSession, dataTask: URLSessionDataTask, didReceive data: Data) {
        lock.lock()
        buffers[dataTask.taskIdentifier, default: Data()].append(data)
        lock.unlock()
    }

    func urlSession(_ session: URLSession, task: URLSessionTask, didCompleteWithError error: Error?) {
        lock.lock()
        let entry = entries.removeValue(forKey: task.taskIdentifier)
        let body = buffers.removeValue(forKey: task.taskIdentifier) ?? Data()
        lock.unlock()
        guard let entry else { return }
        try? FileManager.default.removeItem(at: entry.stagedURL)
        if let error {
            entry.continuation.resume(throwing: error)
            return
        }
        guard let http = task.response as? HTTPURLResponse,
              (200..<300).contains(http.statusCode),
              let json = try? JSONSerialization.jsonObject(with: body) as? [String: Any],
              let path = json["path"] as? String, !path.isEmpty
        else {
            entry.continuation.resume(throwing: RemoteRPCError.malformed)
            return
        }
        entry.continuation.resume(returning: path)
    }

    func urlSessionDidFinishEvents(forBackgroundURLSession session: URLSession) {
        guard let identifier = session.configuration.identifier else { return }
        Task { @MainActor in
            self.finishBackgroundEvents(identifier: identifier)
        }
    }
}

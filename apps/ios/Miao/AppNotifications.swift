import UIKit
import UserNotifications
import Observation

struct TaskNotificationTarget: Equatable, Identifiable {
    let id = UUID()
    let localSessionID: UUID?
    let remoteHostID: UUID?
    let remoteSessionID: String?
}

enum RemoteTaskNoticeKind {
    case completed(preview: String?)
    case approval
    case question
}

@MainActor @Observable
final class AppNotifications {
    static let shared = AppNotifications()
    static let taskNotificationsKey = "miao.taskNotificationsEnabled"

    private(set) var failure = false
    private(set) var taskAuthorizationStatus: UNAuthorizationStatus = .notDetermined
    var isTaskNotificationPermissionDenied: Bool { taskAuthorizationStatus == .denied }
    var taskNotificationsEnabled: Bool {
        didSet {
            UserDefaults.standard.set(taskNotificationsEnabled, forKey: Self.taskNotificationsKey)
        }
    }
    var pendingTaskTarget: TaskNotificationTarget?

    private var token: Data?
    private weak var model: AppModel?
    private var pendingSignal: String?

    var isForeground = false
    var activeLocalSessionID: UUID?
    var activeRemoteHostID: UUID?
    var activeRemoteSessionID: String?

    private init() {
        self.isForeground = UIApplication.shared.applicationState != .background
        if UserDefaults.standard.object(forKey: Self.taskNotificationsKey) == nil {
            self.taskNotificationsEnabled = true
        } else {
            self.taskNotificationsEnabled = UserDefaults.standard.bool(forKey: Self.taskNotificationsKey)
        }
        // Sync foreground state immediately with UIKit lifecycle notifications so
        // tasks waking from iOS background suspension never race SwiftUI ScenePhase.
        NotificationCenter.default.addObserver(
            forName: UIApplication.willEnterForegroundNotification,
            object: nil,
            queue: .main
        ) { [weak self] _ in
            Task { @MainActor [weak self] in
                self?.isForeground = true
                self?.clearDeliveredNotificationForActiveSession()
            }
        }
        NotificationCenter.default.addObserver(
            forName: UIApplication.didBecomeActiveNotification,
            object: nil,
            queue: .main
        ) { [weak self] _ in
            Task { @MainActor [weak self] in
                self?.isForeground = true
                self?.clearDeliveredNotificationForActiveSession()
            }
        }
        NotificationCenter.default.addObserver(
            forName: UIApplication.didEnterBackgroundNotification,
            object: nil,
            queue: .main
        ) { [weak self] _ in
            Task { @MainActor [weak self] in
                self?.isForeground = false
            }
        }
    }

    private var isCurrentlyInForeground: Bool {
        isForeground || UIApplication.shared.applicationState != .background
    }

    func shouldSuppressTaskNotification(
        kind: String,
        localSessionID: String? = nil,
        remoteHostID: String? = nil,
        remoteSessionID: String? = nil
    ) -> Bool {
        guard isCurrentlyInForeground else { return false }
        if kind == "local",
           let rawID = localSessionID,
           let id = UUID(uuidString: rawID) {
            return activeRemoteSessionID == nil && activeLocalSessionID == id
        }
        if kind == "remote",
           let rawHost = remoteHostID,
           let hostID = UUID(uuidString: rawHost),
           let sessionID = remoteSessionID {
            return activeRemoteHostID == hostID && activeRemoteSessionID == sessionID
        }
        return false
    }

    private func clearDeliveredNotificationForActiveSession() {
        guard AppTestConfiguration.runID == nil else { return }
        var ids: [String] = []
        if let hostID = activeRemoteHostID, let sessionID = activeRemoteSessionID {
            for suffix in ["done", "approval", "question"] {
                ids.append("miao.task.remote.\(hostID.uuidString).\(sessionID).\(suffix)")
            }
        } else if let localID = activeLocalSessionID {
            ids.append("miao.task.local.\(localID.uuidString)")
        }
        guard !ids.isEmpty else { return }
        UNUserNotificationCenter.current().removeDeliveredNotifications(withIdentifiers: ids)
    }

    func bind(_ model: AppModel) {
        self.model = model
        if let token { model.receivePushToken(token) }
        if let pendingSignal { self.pendingSignal = nil; model.openNotification(pendingSignal) }
        Task { await refreshTaskAuthorizationStatus() }
    }

    func received(_ token: Data) {
        self.token = token
        failure = false
        model?.receivePushToken(token)
    }

    func failed() {
        token = nil
        failure = true
        model?.pushRegistrationFailed()
    }

    func forget() { token = nil }

    func open(_ signalID: String) {
        guard signalID.range(of: "^[A-Za-z0-9_-]{16,128}$", options: .regularExpression) != nil else { return }
        if let model { model.openNotification(signalID) }
        else { pendingSignal = signalID }
    }

    func refreshTaskAuthorizationStatus() async {
        guard AppTestConfiguration.runID == nil else { return }
        let settings = await UNUserNotificationCenter.current().notificationSettings()
        taskAuthorizationStatus = settings.authorizationStatus
    }

    func ensureTaskNotificationPermissionIfNeeded() {
        guard taskNotificationsEnabled,
              AppTestConfiguration.runID == nil,
              UIApplication.shared.applicationState == .active
        else { return }
        Task {
            let center = UNUserNotificationCenter.current()
            let settings = await center.notificationSettings()
            self.taskAuthorizationStatus = settings.authorizationStatus
            guard settings.authorizationStatus == .notDetermined else { return }
            let granted = (try? await center.requestAuthorization(options: [.alert, .sound, .badge])) ?? false
            await self.refreshTaskAuthorizationStatus()
            if !granted {
                self.taskNotificationsEnabled = false
            }
        }
    }

    @discardableResult
    func setTaskNotificationsEnabled(_ enabled: Bool) async -> Bool {
        taskNotificationsEnabled = enabled
        guard enabled else { return true }
        guard AppTestConfiguration.runID == nil else { return true }
        let center = UNUserNotificationCenter.current()
        let settings = await center.notificationSettings()
        taskAuthorizationStatus = settings.authorizationStatus
        switch settings.authorizationStatus {
        case .authorized, .provisional, .ephemeral:
            return true
        case .notDetermined:
            let granted = (try? await center.requestAuthorization(options: [.alert, .sound, .badge])) ?? false
            await refreshTaskAuthorizationStatus()
            if !granted { taskNotificationsEnabled = false }
            return granted
        case .denied:
            taskNotificationsEnabled = false
            return false
        @unknown default:
            return false
        }
    }

    func setForeground(_ foreground: Bool) {
        isForeground = foreground
        if foreground { clearDeliveredNotificationForActiveSession() }
    }

    func setActiveLocalSession(_ sessionID: UUID?) {
        activeLocalSessionID = sessionID
        if isCurrentlyInForeground { clearDeliveredNotificationForActiveSession() }
    }

    func setActiveRemoteSession(hostID: UUID?, sessionID: String?) {
        activeRemoteHostID = hostID
        activeRemoteSessionID = sessionID
        if isCurrentlyInForeground { clearDeliveredNotificationForActiveSession() }
    }

    func openTaskTarget(localSessionID: UUID? = nil, remoteHostID: UUID? = nil, remoteSessionID: String? = nil) {
        pendingTaskTarget = TaskNotificationTarget(
            localSessionID: localSessionID,
            remoteHostID: remoteHostID,
            remoteSessionID: remoteSessionID
        )
    }

    func notifyLocalTaskCompleted(sessionID: UUID, title: String, preview: String?) {
        Task {
            await notifyLocalTaskCompletedAsync(sessionID: sessionID, title: title, preview: preview)
        }
    }

    func notifyLocalTaskCompletedAsync(sessionID: UUID, title: String, preview: String?) async {
        guard taskNotificationsEnabled, AppTestConfiguration.runID == nil else { return }
        let localID = sessionID.uuidString
        // Suppress when user is already returning to or actively viewing this exact chat.
        if shouldSuppressTaskNotification(kind: "local", localSessionID: localID) {
            return
        }
        let cleanTitle = title.trimmingCharacters(in: .whitespacesAndNewlines)
        let displayTitle = cleanTitle.isEmpty || cleanTitle == "新对话" ? "Miao" : cleanTitle
        let body = Self.formatPreview(preview, fallback: "回复已完成")
        let identifier = "miao.task.local.\(localID)"
        await scheduleLocalNotificationAsync(
            identifier: identifier,
            title: displayTitle,
            body: body,
            kind: "local",
            localSessionID: localID
        )
    }

    func notifyRemoteTaskEvent(
        hostID: UUID,
        hostLabel: String,
        sessionID: String,
        sessionTitle: String,
        kind: RemoteTaskNoticeKind
    ) {
        guard taskNotificationsEnabled, AppTestConfiguration.runID == nil else { return }
        if model?.isMuted(sessionID) == true { return }
        let hostIDString = hostID.uuidString
        // Suppress when user is already returning to or actively viewing this exact remote session.
        if shouldSuppressTaskNotification(kind: "remote", remoteHostID: hostIDString, remoteSessionID: sessionID) {
            return
        }
        let cleanHost = hostLabel.trimmingCharacters(in: .whitespacesAndNewlines)
        let cleanSession = sessionTitle.trimmingCharacters(in: .whitespacesAndNewlines)
        let title: String
        if !cleanHost.isEmpty && !cleanSession.isEmpty {
            title = "\(cleanHost) · \(cleanSession)"
        } else if !cleanSession.isEmpty {
            title = cleanSession
        } else if !cleanHost.isEmpty {
            title = cleanHost
        } else {
            title = "Miao 远程任务"
        }
        let body: String
        let kindSuffix: String
        switch kind {
        case .completed(let preview):
            body = Self.formatPreview(preview, fallback: "任务已完成")
            kindSuffix = "done"
        case .approval:
            body = "有待批准的操作，点击查看"
            kindSuffix = "approval"
        case .question:
            body = "等待你的回复，点击查看"
            kindSuffix = "question"
        }
        let identifier = "miao.task.remote.\(hostIDString).\(sessionID).\(kindSuffix)"
        scheduleLocalNotification(
            identifier: identifier,
            title: title,
            body: body,
            kind: "remote",
            remoteHostID: hostIDString,
            remoteSessionID: sessionID
        )
    }

    private func scheduleLocalNotification(
        identifier: String,
        title: String,
        body: String,
        kind: String,
        localSessionID: String? = nil,
        remoteHostID: String? = nil,
        remoteSessionID: String? = nil
    ) {
        Task {
            await scheduleLocalNotificationAsync(
                identifier: identifier,
                title: title,
                body: body,
                kind: kind,
                localSessionID: localSessionID,
                remoteHostID: remoteHostID,
                remoteSessionID: remoteSessionID
            )
        }
    }

    private func scheduleLocalNotificationAsync(
        identifier: String,
        title: String,
        body: String,
        kind: String,
        localSessionID: String? = nil,
        remoteHostID: String? = nil,
        remoteSessionID: String? = nil
    ) async {
        let center = UNUserNotificationCenter.current()
        let settings = await center.notificationSettings()
        self.taskAuthorizationStatus = settings.authorizationStatus
        if self.shouldSuppressTaskNotification(
            kind: kind,
            localSessionID: localSessionID,
            remoteHostID: remoteHostID,
            remoteSessionID: remoteSessionID
        ) {
            return
        }
        let allowed: Bool
        switch settings.authorizationStatus {
        case .authorized, .provisional, .ephemeral:
            allowed = true
        case .notDetermined:
            // Request once softly when a task actually finishes (like ChatGPT).
            let granted = (try? await center.requestAuthorization(options: [.alert, .sound, .badge])) ?? false
            await self.refreshTaskAuthorizationStatus()
            allowed = granted
        default:
            allowed = false
        }
        guard allowed else { return }
        if self.shouldSuppressTaskNotification(
            kind: kind,
            localSessionID: localSessionID,
            remoteHostID: remoteHostID,
            remoteSessionID: remoteSessionID
        ) {
            return
        }
        var userInfo: [AnyHashable: Any] = ["miaoTaskKind": kind]
        if let localSessionID { userInfo["localSessionID"] = localSessionID }
        if let remoteHostID { userInfo["remoteHostID"] = remoteHostID }
        if let remoteSessionID { userInfo["remoteSessionID"] = remoteSessionID }
        let content = UNMutableNotificationContent()
        content.title = title
        content.body = body
        content.sound = .default
        content.userInfo = userInfo
        if #available(iOS 15.0, *) {
            content.interruptionLevel = .active
        }
        let request = UNNotificationRequest(identifier: identifier, content: content, trigger: nil)
        try? await center.add(request)
    }

    nonisolated static func formatPreview(_ raw: String?, fallback: String) -> String {
        guard let raw else { return fallback }
        let stripped = raw
            .replacingOccurrences(of: "```[\\s\\S]*?```", with: " [代码] ", options: .regularExpression)
            .replacingOccurrences(of: "(?m)^#{1,6}\\s+", with: "", options: .regularExpression)
            .replacingOccurrences(of: "[*_`>]", with: "", options: .regularExpression)
            .replacingOccurrences(of: "\\s+", with: " ", options: .regularExpression)
            .trimmingCharacters(in: .whitespacesAndNewlines)
        guard !stripped.isEmpty else { return fallback }
        if stripped.count <= 100 { return stripped }
        return String(stripped.prefix(99)) + "…"
    }
}

private struct NotificationCompletionBox<Value>: @unchecked Sendable {
    let value: Value
}

@MainActor
final class MiaoApplicationDelegate: NSObject, UIApplicationDelegate, UNUserNotificationCenterDelegate {
    func application(_ application: UIApplication, didFinishLaunchingWithOptions launchOptions: [UIApplication.LaunchOptionsKey: Any]? = nil) -> Bool {
        UNUserNotificationCenter.current().delegate = self
        ContinuedTurnCoordinator.shared.registerIfSupported()
        ContinuedTurnCoordinator.shared.cleanupStaleOnLaunch()
        return true
    }
    nonisolated func userNotificationCenter(
        _ center: UNUserNotificationCenter,
        willPresent notification: UNNotification,
        withCompletionHandler completionHandler: @escaping (UNNotificationPresentationOptions) -> Void
    ) {
        let userInfo = notification.request.content.userInfo
        let kind = userInfo["miaoTaskKind"] as? String
        let localID = userInfo["localSessionID"] as? String
        let remoteHostID = userInfo["remoteHostID"] as? String
        let remoteSessionID = userInfo["remoteSessionID"] as? String
        let box = NotificationCompletionBox(value: completionHandler)
        let deliver: @MainActor @Sendable () -> Void = {
            let options: UNNotificationPresentationOptions
            if let kind {
                let suppressed = AppNotifications.shared.shouldSuppressTaskNotification(
                    kind: kind,
                    localSessionID: localID,
                    remoteHostID: remoteHostID,
                    remoteSessionID: remoteSessionID
                )
                options = suppressed ? [] : [.banner, .sound]
            } else {
                options = [.banner, .sound, .badge]
            }
            box.value(options)
        }
        if Thread.isMainThread {
            MainActor.assumeIsolated(deliver)
        } else {
            DispatchQueue.main.async {
                MainActor.assumeIsolated(deliver)
            }
        }
    }
    nonisolated func userNotificationCenter(
        _ center: UNUserNotificationCenter,
        didReceive response: UNNotificationResponse,
        withCompletionHandler completionHandler: @escaping () -> Void
    ) {
        let isDefaultAction = response.actionIdentifier == UNNotificationDefaultActionIdentifier
        let userInfo = response.notification.request.content.userInfo
        let kind = userInfo["miaoTaskKind"] as? String
        let rawLocalID = userInfo["localSessionID"] as? String
        let rawRemoteHostID = userInfo["remoteHostID"] as? String
        let remoteSessionID = userInfo["remoteSessionID"] as? String
        let signalID = userInfo["signalID"] as? String
        let box = NotificationCompletionBox(value: completionHandler)
        let deliver: @MainActor @Sendable () -> Void = {
            defer { box.value() }
            guard isDefaultAction else { return }
            if let kind {
                if kind == "local",
                   let rawLocalID,
                   let id = UUID(uuidString: rawLocalID) {
                    AppNotifications.shared.openTaskTarget(localSessionID: id)
                    return
                }
                if kind == "remote",
                   let rawRemoteHostID,
                   let hostID = UUID(uuidString: rawRemoteHostID),
                   let remoteSessionID,
                   !remoteSessionID.isEmpty {
                    AppNotifications.shared.openTaskTarget(remoteHostID: hostID, remoteSessionID: remoteSessionID)
                    return
                }
            }
            if let signalID {
                AppNotifications.shared.open(signalID)
            }
        }
        if Thread.isMainThread {
            MainActor.assumeIsolated(deliver)
        } else {
            DispatchQueue.main.async {
                MainActor.assumeIsolated(deliver)
            }
        }
    }
    func application(_ application: UIApplication, didRegisterForRemoteNotificationsWithDeviceToken deviceToken: Data) {
        AppNotifications.shared.received(deviceToken)
    }
    func application(_ application: UIApplication, didFailToRegisterForRemoteNotificationsWithError error: Error) {
        AppNotifications.shared.failed()
    }
    func application(_ application: UIApplication, handleEventsForBackgroundURLSession identifier: String, completionHandler: @escaping () -> Void) {
        if identifier == BackgroundLLMManager.sessionIdentifier {
            BackgroundLLMManager.shared.handleBackgroundEvents(identifier: identifier, completionHandler: completionHandler)
            return
        }
        BackgroundUploadManager.shared.handleBackgroundEvents(identifier: identifier, completionHandler: completionHandler)
    }
}

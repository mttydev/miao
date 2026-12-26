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

    var isForeground = true
    var activeLocalSessionID: UUID?
    var activeRemoteHostID: UUID?
    var activeRemoteSessionID: String?

    private init() {
        if UserDefaults.standard.object(forKey: Self.taskNotificationsKey) == nil {
            self.taskNotificationsEnabled = true
        } else {
            self.taskNotificationsEnabled = UserDefaults.standard.bool(forKey: Self.taskNotificationsKey)
        }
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
    }

    func setActiveLocalSession(_ sessionID: UUID?) {
        activeLocalSessionID = sessionID
    }

    func setActiveRemoteSession(hostID: UUID?, sessionID: String?) {
        activeRemoteHostID = hostID
        activeRemoteSessionID = sessionID
    }

    func openTaskTarget(localSessionID: UUID? = nil, remoteHostID: UUID? = nil, remoteSessionID: String? = nil) {
        pendingTaskTarget = TaskNotificationTarget(
            localSessionID: localSessionID,
            remoteHostID: remoteHostID,
            remoteSessionID: remoteSessionID
        )
    }

    func notifyLocalTaskCompleted(sessionID: UUID, title: String, preview: String?) {
        guard taskNotificationsEnabled, AppTestConfiguration.runID == nil else { return }
        // Suppress only when user is actively viewing this exact chat in the foreground.
        if isForeground && activeRemoteSessionID == nil && activeLocalSessionID == sessionID {
            return
        }
        let cleanTitle = title.trimmingCharacters(in: .whitespacesAndNewlines)
        let displayTitle = cleanTitle.isEmpty || cleanTitle == "新对话" ? "Miao" : cleanTitle
        let body = Self.formatPreview(preview, fallback: "回复已完成")
        let identifier = "miao.task.local.\(sessionID.uuidString)"
        let userInfo: [AnyHashable: Any] = [
            "miaoTaskKind": "local",
            "localSessionID": sessionID.uuidString,
        ]
        scheduleLocalNotification(identifier: identifier, title: displayTitle, body: body, userInfo: userInfo)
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
        // Suppress only when user is actively viewing this exact remote session in the foreground.
        if isForeground && activeRemoteHostID == hostID && activeRemoteSessionID == sessionID {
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
        let identifier = "miao.task.remote.\(hostID.uuidString).\(sessionID).\(kindSuffix)"
        let userInfo: [AnyHashable: Any] = [
            "miaoTaskKind": "remote",
            "remoteHostID": hostID.uuidString,
            "remoteSessionID": sessionID,
        ]
        scheduleLocalNotification(identifier: identifier, title: title, body: body, userInfo: userInfo)
    }

    private func scheduleLocalNotification(
        identifier: String,
        title: String,
        body: String,
        userInfo: [AnyHashable: Any]
    ) {
        Task {
            let center = UNUserNotificationCenter.current()
            let settings = await center.notificationSettings()
            await MainActor.run { self.taskAuthorizationStatus = settings.authorizationStatus }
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

@MainActor
final class MiaoApplicationDelegate: NSObject, UIApplicationDelegate, UNUserNotificationCenterDelegate {
    func application(_ application: UIApplication, didFinishLaunchingWithOptions launchOptions: [UIApplication.LaunchOptionsKey: Any]? = nil) -> Bool {
        UNUserNotificationCenter.current().delegate = self
        return true
    }
    nonisolated func userNotificationCenter(
        _ center: UNUserNotificationCenter,
        willPresent notification: UNNotification
    ) async -> UNNotificationPresentationOptions {
        if notification.request.content.userInfo["miaoTaskKind"] != nil {
            return [.banner, .sound]
        }
        return [.banner, .sound, .badge]
    }
    nonisolated func userNotificationCenter(_ center: UNUserNotificationCenter, didReceive response: UNNotificationResponse) async {
        guard response.actionIdentifier == UNNotificationDefaultActionIdentifier else { return }
        let userInfo = response.notification.request.content.userInfo
        if let kind = userInfo["miaoTaskKind"] as? String {
            if kind == "local",
               let rawID = userInfo["localSessionID"] as? String,
               let id = UUID(uuidString: rawID) {
                await MainActor.run { AppNotifications.shared.openTaskTarget(localSessionID: id) }
                return
            }
            if kind == "remote",
               let rawHost = userInfo["remoteHostID"] as? String,
               let hostID = UUID(uuidString: rawHost),
               let sessionID = userInfo["remoteSessionID"] as? String,
               !sessionID.isEmpty {
                await MainActor.run {
                    AppNotifications.shared.openTaskTarget(remoteHostID: hostID, remoteSessionID: sessionID)
                }
                return
            }
        }
        guard let signalID = userInfo["signalID"] as? String else { return }
        await MainActor.run { AppNotifications.shared.open(signalID) }
    }
    func application(_ application: UIApplication, didRegisterForRemoteNotificationsWithDeviceToken deviceToken: Data) {
        AppNotifications.shared.received(deviceToken)
    }
    func application(_ application: UIApplication, didFailToRegisterForRemoteNotificationsWithError error: Error) {
        AppNotifications.shared.failed()
    }
    func application(_ application: UIApplication, handleEventsForBackgroundURLSession identifier: String, completionHandler: @escaping () -> Void) {
        BackgroundUploadManager.shared.handleBackgroundEvents(identifier: identifier, completionHandler: completionHandler)
    }
}

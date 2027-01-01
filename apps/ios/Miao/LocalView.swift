import AVFoundation
import Combine
import MiaoCore
import PhotosUI
import SwiftUI
import UIKit
import UniformTypeIdentifiers

struct RemoteSelection: Equatable {
    let hostID: UUID
    let sessionID: String
}

/// Unified mobile chat surface: on-device conversations and, when Remote
/// Control is enabled with the same GitHub account, connected computers in the
/// same sidebar.
struct LocalView: View {
    @Bindable var agent: LocalAgent
    @Bindable var remote: AppModel
    @AppStorage("miao.remoteEnabled") private var remoteEnabled = false
    @State private var activeRemote: RemoteSelection?
    @State private var creatingRemoteForHost: UUID?
    @State private var sceneID = UUID()
    @State private var configuring = false
    @State private var balancePresented = false
    @State private var sidebarVisible = false
    /// False while the reader is looking further up; then streaming must not
    /// yank the transcript back down.
    @State private var followsLatest = true
    @State private var isNearBottom = true
    @State private var bottomAnchorVisible = true
    @State private var userDragging = false
    @State private var hasOverflowBelow = false
    @State private var suppressUnpinUntil: Date = .distantPast
    @State private var streamingPinTask: Task<Void, Never>?
    @State private var lastStreamingPinAt: CFAbsoluteTime = 0
    @State private var appearance = false
    @State private var accountPresented = false
    @State private var pairingPresented = false
    @State private var pairingURI = ""
    @State private var settingsPresented = false
    @State private var guidePresented = false
    @State private var renamingCurrent = false
    @State private var renameDraft = ""
    @State private var creatingGroupForCurrent = false
    @State private var newGroupDraft = ""
    @State private var viewing: String?
    @State private var previewingLocalFile: RemoteDownloadedFile?
    @State private var selectingMessageText: String?
    @State private var inlineSelectingRowID: String?
    @State private var inlineSelectingTapPoint: CGPoint?
    @State private var activeLocalQuestion: QuestionPromptRequest?
    @State private var dismissedLocalQuestionID: String?
    @State private var localQuestionSubmitted = false
    @State private var localQuestionNotice: String?
    @State private var copiedMessageID: UUID?
    @State private var liveAssistantIDs = Set<UUID>()
    @State private var liveUserIDs = Set<UUID>()
    @State private var pinTask: Task<Void, Never>?
    @State private var dismissComposerToken = 0
    @State private var resetComposerToken = 0
    @State private var focusPinToken = 0
    @State private var pendingEditDraft: LocalEditDraftRequest?
    @AppStorage("localAccent") private var accent = 0
    @AppStorage("miao.hapticsEnabled") private var hapticsEnabled = true

    private var tint: Color {
        switch accent {
        case 1: return .green
        case 2: return .orange
        case 3: return .purple
        default: return .accentColor
        }
    }
    @Environment(\.scenePhase) private var phase
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    /// One motion for the drawer, matching the remote tab's: the scrim fades
    /// while the panel slides from the leading edge and fades with it.
    private var drawerAnimation: Animation? {
        reduceMotion ? nil : .timingCurve(0.22, 1, 0.36, 1, duration: 0.3)
    }

    private func consumePendingTaskNotification() {
        guard let target = AppNotifications.shared.pendingTaskTarget else { return }
        AppNotifications.shared.pendingTaskTarget = nil
        if let localID = target.localSessionID {
            activeRemote = nil
            agent.selectSession(localID)
            sidebarVisible = false
            return
        }
        if let hostID = target.remoteHostID, let sessionID = target.remoteSessionID {
            remoteEnabled = true
            activeRemote = RemoteSelection(hostID: hostID, sessionID: sessionID)
            sidebarVisible = false
        }
    }

    private func handleIncomingURL(_ url: URL) {
        if url.host?.lowercased() == "auth" { return }
        if url.host?.lowercased() == "wallet-refresh" {
            Task { await remote.syncMiaoWallet() }
            return
        }
        if url.host?.lowercased() == "local-session",
           let idString = url.pathComponents.dropFirst().first,
           let sessionID = UUID(uuidString: idString) {
            activeRemote = nil
            agent.selectSession(sessionID)
            sidebarVisible = false
            return
        }
        let raw = url.absoluteString
        guard raw.hasPrefix("miao://pair") || url.host?.lowercased() == "pair" else { return }
        pairingURI = raw
        if remote.accountSignedIn || AppTestConfiguration.allowLegacyTransport {
            pairingPresented = true
        } else {
            accountPresented = true
        }
    }

    @ViewBuilder
    private var primarySurface: some View {
        Group {
            if let selected = activeRemote, let pair = remoteSession(for: selected) {
                SessionView(
                    client: pair.0,
                    session: pair.1,
                    showsSidebarToggle: true,
                    onSidebar: { sidebarVisible ? close() : open() },
                    onNewSession: {
                        if pair.0.ready && pair.0.record.grant.permissions.contains(.sessionCreate) {
                            creatingRemoteForHost = selected.hostID
                        } else {
                            activeRemote = nil
                            agent.newSession()
                        }
                        tap()
                    },
                    onClosed: {
                        activeRemote = nil
                    }
                )
                .id("\(selected.hostID.uuidString):\(selected.sessionID)")
            } else {
                localChatSurface
            }
        }
        .overlay(alignment: .leading) {
            if !sidebarVisible {
                // Dedicated leading-edge swipe grabber so swiping to open the drawer
                // never simultaneously activates file links or cards in the chat List,
                // while leaving bottom composer controls untouched.
                Color.clear
                    .frame(width: 20)
                    .padding(.bottom, 84)
                    .contentShape(Rectangle())
                    .gesture(
                        DragGesture(minimumDistance: 20).onEnded { value in
                            if value.translation.width > 56 && abs(value.translation.width) > abs(value.translation.height) {
                                open()
                            }
                        }
                    )
            }
        }
        .alert("重命名会话", isPresented: $renamingCurrent) {
            TextField("名称", text: $renameDraft)
            Button("保存") {
                if let id = agent.currentID { agent.renameSession(id, title: renameDraft) }
            }
            Button("取消", role: .cancel) {}
        }
        .alert("新建分组", isPresented: $creatingGroupForCurrent) {
            TextField("分组名称", text: $newGroupDraft)
            Button("创建") {
                if let group = agent.createGroup(name: newGroupDraft), let id = agent.currentID {
                    agent.moveSession(id, to: group.id)
                }
            }
            Button("取消", role: .cancel) {}
        }
        .sheet(isPresented: $configuring) {
            LocalConfigView(
                agent: agent,
                onOpenBalance: {
                    configuring = false
                    balancePresented = true
                }
            )
            .presentationDragIndicator(.visible)
            .presentationCornerRadius(28)
        }
        .sheet(isPresented: $balancePresented) {
            ProviderBalanceSheet(
                agent: agent,
                remote: remote,
                onOpenProviders: {
                    balancePresented = false
                    configuring = true
                }
            )
            .presentationDragIndicator(.visible)
            .presentationCornerRadius(28)
        }
        .fullScreenCover(isPresented: $settingsPresented) {
            MiaoSettingsView(
                showsArchived: true,
                agent: agent,
                remote: remote,
                onOpenProviders: {
                    settingsPresented = false
                    configuring = true
                },
                onOpenGuide: {
                    settingsPresented = false
                    guidePresented = true
                },
                onSyncRemote: {
                    Task { await manualRefreshRemote() }
                },
                onOpenLocalSession: { sessionID in
                    settingsPresented = false
                    activeRemote = nil
                    agent.selectSession(sessionID)
                },
                onOpenRemoteSession: { hostID, sessionID in
                    settingsPresented = false
                    remoteEnabled = true
                    activeRemote = RemoteSelection(hostID: hostID, sessionID: sessionID)
                }
            )
        }
    }

    @ViewBuilder
    private var surfaceWithAccountAndMediaSheets: some View {
        primarySurface
            .sheet(isPresented: $guidePresented) {
                UserGuideView()
            }
            .sheet(isPresented: $accountPresented, onDismiss: {
                if !pairingURI.isEmpty, remote.accountSignedIn {
                    pairingPresented = true
                }
            }) {
                AccountSheetView(
                    remote: remote,
                    remoteEnabled: $remoteEnabled,
                    activeRemote: $activeRemote,
                    onRefresh: {
                        Task { await manualRefreshRemote() }
                    },
                    onOpenGuide: {
                        accountPresented = false
                        guidePresented = true
                    }
                )
            }
            .sheet(isPresented: $pairingPresented, onDismiss: {
                pairingURI = ""
            }) {
                PairingView(model: remote, initialURI: $pairingURI)
            }
            .onOpenURL(perform: handleIncomingURL)
            .sheet(isPresented: Binding(get: { creatingRemoteForHost != nil }, set: { if !$0 { creatingRemoteForHost = nil } })) {
                if let hostID = creatingRemoteForHost, let client = remote.clients[hostID] {
                    CreateSessionView(client: client) { created in
                        activeRemote = RemoteSelection(hostID: hostID, sessionID: created)
                        creatingRemoteForHost = nil
                        close()
                    }
                }
            }
            .sheet(item: Binding(get: { viewing.map(ViewedImage.init) }, set: { viewing = $0?.encoded })) { item in
                ZStack {
                    Color.black.ignoresSafeArea()
                    if let data = Data(base64Encoded: item.encoded), let image = UIImage(data: data) {
                        Image(uiImage: image).resizable().scaledToFit()
                    }
                }
                .onTapGesture { viewing = nil }
            }
            .sheet(item: $previewingLocalFile) { file in
                RemoteFilePreviewSheet(file: file)
            }
            .sheet(isPresented: Binding(
                get: { selectingMessageText != nil },
                set: { if !$0 { selectingMessageText = nil } }
            )) {
                if let text = selectingMessageText {
                    SelectableTextSheet(text: text)
                }
            }
    }

    @ViewBuilder
    private var surfaceWithQuestionAndAppearance: some View {
        surfaceWithAccountAndMediaSheets
            .sheet(item: $activeLocalQuestion, onDismiss: {
                if let pending = agent.pendingQuestion {
                    dismissedLocalQuestionID = pending.id
                }
            }) { request in
                QuestionPromptSheet(
                    request: request,
                    sourceLabel: "来自本机 miao",
                    sourceIcon: "iphone",
                    submitted: localQuestionSubmitted,
                    onSubmit: { answers in
                        completeLocalQuestion(answers: answers, rejected: false)
                    },
                    onSkip: {
                        completeLocalQuestion(answers: [], rejected: true)
                    }
                )
                .presentationDetents([.medium, .large])
                .presentationDragIndicator(.visible)
                .presentationCornerRadius(28)
            }
            .onChange(of: agent.pendingQuestion?.id) { _, _ in
                if let pending = agent.pendingQuestion {
                    if dismissedLocalQuestionID != pending.id {
                        activeLocalQuestion = pending
                    }
                } else {
                    activeLocalQuestion = nil
                    dismissedLocalQuestionID = nil
                }
            }
            .onAppear {
                agent.reloadProtectedDataIfNeeded()
                if let pending = agent.pendingQuestion, dismissedLocalQuestionID != pending.id {
                    activeLocalQuestion = pending
                }
            }
            .onReceive(NotificationCenter.default.publisher(for: UIApplication.protectedDataDidBecomeAvailableNotification)) { _ in
                agent.reloadProtectedDataIfNeeded()
            }
            .sheet(isPresented: $appearance) {
                NavigationStack {
                    Form {
                        Section {
                            Toggle("自动允许本机工具", isOn: Binding(
                                get: { agent.autoAllowTools },
                                set: { agent.autoAllowTools = $0 }
                            ))
                            .accessibilityIdentifier("localAutoAllow")
                            Picker("主题色", selection: $accent) {
                                Text("默认").tag(0)
                                Text("绿").tag(1)
                                Text("橙").tag(2)
                                Text("紫").tag(3)
                            }
                            .pickerStyle(.segmented)
                        } footer: {
                            Text("只影响这台手机上的显示，不改变模型输出。")
                        }
                    }
                    .navigationTitle("外观")
                    .navigationBarTitleDisplayMode(.inline)
                    .toolbar { ToolbarItem(placement: .confirmationAction) { Button("完成") { appearance = false } } }
                }
                .presentationDetents([.medium])
            }
            .task(id: agent.selectedID) {
                await refreshActiveBalanceIfSupported(force: false)
            }
            .onChange(of: agent.busy) { wasBusy, isBusy in
                if wasBusy && !isBusy {
                    Task { await refreshActiveBalanceIfSupported(force: true) }
                }
            }
    }

    @ViewBuilder
    private var surfaceWithUIStateObservers: some View {
        surfaceWithQuestionAndAppearance
            .onDisappear {
                dismissComposerToken &+= 1
                Task { await detachRemote() }
            }
            .onChange(of: sidebarVisible) { _, open in
                if open {
                    previewingLocalFile = nil
                }
            }
            .onChange(of: activeRemote) { _, _ in
                previewingLocalFile = nil
            }
            .onChange(of: agent.currentID) { _, newID in
                previewingLocalFile = nil
                AppNotifications.shared.setActiveLocalSession(newID)
            }
            .onChange(of: activeRemote) { _, selection in
                AppNotifications.shared.setActiveRemoteSession(
                    hostID: selection?.hostID,
                    sessionID: selection?.sessionID
                )
            }
            .onChange(of: phase) { _, value in
                AppNotifications.shared.setForeground(value == .active)
                if value == .active {
                    agent.reloadProtectedDataIfNeeded()
                    if remote.accountSignedIn {
                        Task { await agent.syncAccountChats(forceFull: false) }
                    }
                    consumePendingTaskNotification()
                }
                if value == .background { dismissComposerToken &+= 1 }
                Task { await updateRemotePhase(value) }
            }
    }

    @ViewBuilder
    private var surfaceWithAccountObservers: some View {
        surfaceWithUIStateObservers
            .onChange(of: remote.accountSignedIn) { _, signedIn in
                if !signedIn {
                    agent.bindAccountSync(accountKeyProvider: nil, transport: nil)
                    activeRemote = nil
                    agent.removeManagedMiaoWallet()
                    if !remote.accountBusy { remoteEnabled = false }
                } else {
                    agent.bindAccountSync(
                        accountKeyProvider: { await remote.currentAccountSyncKey() },
                        transport: { since, groups, sessions in
                            try await remote.syncChatHistory(since: since, groups: groups, sessions: sessions)
                        },
                        fileTransport: LocalAgent.ChatFileSyncTransport(
                            existingFiles: { hashes in try await remote.existingChatFiles(hashes: hashes) },
                            uploadFile: { sha, name, mime, data in
                                try await remote.uploadChatFile(sha256: sha, name: name, mimeType: mime, data: data)
                            },
                            downloadFile: { sha in try await remote.downloadChatFile(sha256: sha) }
                        )
                    )
                    Task { await agent.syncAccountChats(forceFull: false) }
                    if remoteEnabled {
                        Task { await syncRemoteConnections() }
                    }
                }
            }
            .onChange(of: remote.walletSnapshot) { _, snap in
                if let snap {
                    agent.applyManagedMiaoWallet(snap)
                }
            }
            .onChange(of: remote.notificationDestination?.id) { _, _ in
                if let destination = remote.notificationDestination {
                    remote.notificationDestination = nil
                    remoteEnabled = true
                    activeRemote = RemoteSelection(hostID: destination.hostID, sessionID: destination.summary.id)
                }
            }
            .onChange(of: AppNotifications.shared.pendingTaskTarget?.id) { _, _ in
                consumePendingTaskNotification()
            }
    }

    @ViewBuilder
    private var surfaceWithLifecycle: some View {
        surfaceWithAccountObservers
            .task {
                AppNotifications.shared.setForeground(phase == .active)
                AppNotifications.shared.setActiveLocalSession(agent.currentID)
                AppNotifications.shared.setActiveRemoteSession(
                    hostID: activeRemote?.hostID,
                    sessionID: activeRemote?.sessionID
                )
                consumePendingTaskNotification()
                await remote.load()
                if let snap = remote.walletSnapshot {
                    agent.applyManagedMiaoWallet(snap)
                }
                if remote.accountSignedIn {
                    agent.bindAccountSync(
                        accountKeyProvider: { await remote.currentAccountSyncKey() },
                        transport: { since, groups, sessions in
                            try await remote.syncChatHistory(since: since, groups: groups, sessions: sessions)
                        },
                        fileTransport: LocalAgent.ChatFileSyncTransport(
                            existingFiles: { hashes in try await remote.existingChatFiles(hashes: hashes) },
                            uploadFile: { sha, name, mime, data in
                                try await remote.uploadChatFile(sha256: sha, name: name, mimeType: mime, data: data)
                            },
                            downloadFile: { sha in try await remote.downloadChatFile(sha256: sha) }
                        )
                    )
                    await agent.syncAccountChats(forceFull: false)
                }
                if remoteEnabled && remote.accountSignedIn {
                    await syncRemoteConnections()
                }
            }
            .task(id: remote.accountSignedIn) {
                guard remote.accountSignedIn else { return }
                while !Task.isCancelled && remote.accountSignedIn {
                    do { try await Task.sleep(for: .seconds(60)) } catch { return }
                    if phase == .active && remote.accountSignedIn {
                        await agent.syncAccountChats(forceFull: false)
                    }
                }
            }
            .task(id: remoteEnabled) {
                guard remoteEnabled else {
                    activeRemote = nil
                    await detachRemote()
                    return
                }
                while !Task.isCancelled && remoteEnabled {
                    if phase == .active && remote.accountSignedIn {
                        await syncRemoteConnections()
                    }
                    do { try await Task.sleep(for: .seconds(60)) } catch { return }
                }
            }
    }

    var body: some View {
        GeometryReader { geo in
            let drawerWidth = min(geo.size.width * 0.82, 360)
            ZStack(alignment: .leading) {
                NavigationStack {
                    surfaceWithLifecycle
                }
                .offset(x: sidebarVisible ? drawerWidth : 0)
                .allowsHitTesting(!sidebarVisible)
                .accessibilityHidden(sidebarVisible)

                if sidebarVisible {
                    HStack(spacing: 0) {
                        Spacer().frame(width: drawerWidth)
                        Color.clear.contentShape(Rectangle()).onTapGesture { close() }
                    }
                    .frame(maxHeight: .infinity)
                    SessionDrawer(
                        agent: agent,
                        remote: remote,
                        remoteEnabled: $remoteEnabled,
                        activeRemote: $activeRemote,
                        close: close,
                        onAccount: { accountPresented = true },
                        onSettings: { settingsPresented = true },
                        onProviders: { configuring = true },
                        onAppearance: { appearance = true },
                        onGuide: { guidePresented = true },
                        onCreateRemoteSession: { hostID in creatingRemoteForHost = hostID },
                        onSyncRemote: { Task { await manualRefreshRemote() } }
                    )
                        .frame(width: drawerWidth)
                        .frame(maxHeight: .infinity)
                        .background(drawerSurface, ignoresSafeAreaEdges: [.top, .bottom, .leading])
                        .overlay(alignment: .trailing) {
                            Rectangle()
                                .fill(Color.primary.opacity(0.08))
                                .frame(width: 0.5)
                                .ignoresSafeArea(edges: [.top, .bottom])
                        }
                        .shadow(color: .black.opacity(0.14), radius: 24, x: 8, y: 0)
                        .transition(
                            .asymmetric(
                                insertion: .move(edge: .leading),
                                removal: .move(edge: .leading)
                            )
                        )
                        .simultaneousGesture(DragGesture(minimumDistance: 24).onEnded { value in
                            if value.translation.width < -60 && abs(value.translation.width) > abs(value.translation.height) {
                                close()
                            }
                        })
                }
            }
            .animation(drawerAnimation, value: sidebarVisible)
            .tint(tint)
        }
    }

    private var localChatSurface: some View {
        VStack(spacing: 0) {
            if let current = agent.currentSession, current.isArchived {
                HStack(spacing: 8) {
                    Image(systemName: "archivebox.fill")
                    Text("该会话已归档")
                        .font(.footnote)
                    Spacer(minLength: 4)
                    Button("取消归档") {
                        agent.unarchiveSession(current.id)
                        tap()
                    }
                    .font(.footnote.weight(.semibold))
                }
                .foregroundStyle(.brown)
                .padding(.horizontal, 14)
                .padding(.vertical, 8)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(.bar)
                .overlay(Color.brown.opacity(0.10))
            }
            if !agent.ready {
                setup
            } else {
                transcript
            }
            if let approval = agent.approval { approvalCard(approval) }
            if let pending = agent.pendingQuestion {
                pendingQuestionBar(pending)
            } else if let notice = localQuestionNotice {
                HStack(spacing: 6) {
                    Image(systemName: "checkmark.circle.fill")
                        .font(.caption)
                        .foregroundStyle(.green)
                    Text(notice)
                        .font(.caption)
                        .foregroundStyle(.secondary)
                        .lineLimit(1)
                    Spacer()
                }
                .padding(.horizontal, 16)
                .padding(.top, 4)
            }
            LocalComposerView(
                agent: agent,
                tint: tint,
                hapticsEnabled: hapticsEnabled,
                dismissToken: dismissComposerToken,
                resetToken: resetComposerToken,
                editDraft: pendingEditDraft,
                onConfigure: { configuring = true },
                onFocusOpened: { focusPinToken &+= 1 },
                onSend: { text, pendingAttachments in
                    inlineSelectingRowID = nil
                    inlineSelectingTapPoint = nil
                    followsLatest = true
                    suppressUnpinUntil = Date().addingTimeInterval(0.75)
                    Task {
                        await agent.send(text, attachments: pendingAttachments)
                        if let latest = agent.messages.last, latest.role == .user {
                            liveUserIDs.insert(latest.id)
                        }
                    }
                }
            )
        }
        .navigationTitle(agent.currentTitle)
        .navigationBarTitleDisplayMode(.inline)
        .toolbar {
            if showsPricingBadgeInTopBar {
                ToolbarItem(placement: .topBarTrailing) {
                    MiaoPricingBadge(compact: true)
                        .fixedSize()
                }
            }
            ToolbarItem(placement: .topBarTrailing) {
                Button {
                    balancePresented = true
                    tap()
                } label: {
                    if let badge = activeBalanceBadge {
                        Text(badge)
                            .font(.system(size: 12, weight: .semibold).monospacedDigit())
                            .foregroundStyle(tint)
                            .lineLimit(1)
                            .fixedSize()
                    } else {
                        Image(systemName: "creditcard")
                    }
                }
                .accessibilityIdentifier("localTopBalance")
                .accessibilityLabel(activeBalanceBadge.map { "查看余额与配额，当前 \($0)" } ?? "查看余额与配额")
            }
            ToolbarItem(placement: .topBarTrailing) {
                Button {
                    activeRemote = nil
                    agent.newSession()
                    tap()
                } label: {
                    Image(systemName: "square.and.pencil")
                }
                .accessibilityIdentifier("localTopNewSession")
                .accessibilityLabel("新会话")
            }
            ToolbarItem(placement: .topBarTrailing) {
                Menu {
                    Menu {
                        ForEach(agent.providers) { item in
                            Button {
                                agent.select(item.id)
                                tap()
                            } label: {
                                Label {
                                    Text(item.model.isEmpty
                                         ? (item.name.isEmpty ? String(localized: "未命名") : item.name)
                                         : agent.displayName(forModelID: item.model, provider: item))
                                } icon: {
                                    Image(systemName: item.id == agent.selectedID ? "checkmark" : "circle")
                                }
                            }
                        }
                        if !agent.providers.isEmpty { Divider() }
                        Button { configuring = true } label: { Label("管理服务商", systemImage: "slider.horizontal.3") }
                    } label: {
                        if agent.provider.model.isEmpty {
                            Label("选择模型", systemImage: "cpu")
                        } else {
                            Label("模型：\(agent.displayName(forModelID: agent.provider.model, provider: agent.provider))", systemImage: "cpu")
                        }
                    }
                    Button {
                        balancePresented = true
                        tap()
                    } label: {
                        if let badge = activeBalanceBadge {
                            Label("余额与配额（\(badge)）", systemImage: "creditcard")
                        } else {
                            Label("余额与配额", systemImage: "creditcard")
                        }
                    }
                    if let current = agent.currentSession {
                        Button {
                            renameDraft = current.title
                            renamingCurrent = true
                        } label: {
                            Label("重命名会话", systemImage: "pencil")
                        }
                        Menu {
                            ForEach(agent.groups) { group in
                                Button {
                                    agent.moveSession(current.id, to: group.id)
                                    tap()
                                } label: {
                                    Label {
                                        Text(group.name)
                                    } icon: {
                                        Image(systemName: current.groupID == group.id ? "checkmark" : "folder")
                                    }
                                }
                            }
                            if current.groupID != nil {
                                Button {
                                    agent.moveSession(current.id, to: nil)
                                    tap()
                                } label: {
                                    Label("移出分组", systemImage: "folder.badge.minus")
                                }
                            }
                            if !agent.groups.isEmpty || current.groupID != nil { Divider() }
                            Button {
                                newGroupDraft = ""
                                creatingGroupForCurrent = true
                            } label: {
                                Label("新建分组并移入…", systemImage: "folder.badge.plus")
                            }
                        } label: {
                            Label("移动到分组", systemImage: "folder")
                        }
                        Button {
                            if current.isArchived {
                                agent.unarchiveSession(current.id)
                            } else {
                                agent.archiveSession(current.id)
                            }
                            tap()
                        } label: {
                            Label(
                                current.isArchived ? "取消归档" : "归档会话",
                                systemImage: current.isArchived ? "tray.and.arrow.up" : "archivebox"
                            )
                        }
                    }
                    Divider()
                    Button { appearance = true } label: { Label("外观", systemImage: "textformat.size") }
                    ShareLink(item: transcriptText) { Label("导出对话", systemImage: "square.and.arrow.up") }
                        .disabled(agent.messages.isEmpty)
                } label: {
                    Image(systemName: "ellipsis.circle")
                }
                .accessibilityIdentifier("localSettings")
                .accessibilityLabel("设置与导出")
            }
            ToolbarItem(placement: .topBarLeading) {
                Button { sidebarVisible ? close() : open() } label: { Image(systemName: "list.bullet") }
                    .accessibilityIdentifier("localSessions")
                    .accessibilityLabel("会话列表")
            }
        }
    }

    private var showsPricingBadgeInTopBar: Bool {
        !agent.ready || agent.balanceKind(for: agent.provider) == .miaoWallet
    }

    private var activeBalanceBadge: String? {
        guard agent.ready else { return remote.walletSnapshot?.formattedHeadlineAmount }
        let active = agent.provider
        let kind = agent.balanceKind(for: active)
        if kind == .miaoWallet {
            return remote.walletSnapshot?.formattedHeadlineAmount
        }
        return agent.providerBalances[active.id]?.compactBadge
    }

    private func refreshActiveBalanceIfSupported(force: Bool) async {
        guard agent.ready else { return }
        let active = agent.provider
        let kind = agent.balanceKind(for: active)
        if kind == .miaoWallet {
            if force || remote.walletSnapshot == nil {
                await remote.syncMiaoWallet()
            }
            return
        }
        if ProviderBalance.supportsLiveQuery(for: kind) {
            await agent.refreshProviderBalance(for: active.id, force: force)
        }
    }

    private func remoteSession(for selection: RemoteSelection) -> (HostClient, RemoteSession)? {
        guard remoteEnabled, remote.accountSignedIn, let client = remote.clients[selection.hostID] else { return nil }
        if let cached = client.sessions[selection.sessionID] { return (client, cached) }
        for list in client.lists.values {
            if let summary = list.first(where: { $0.id == selection.sessionID }) {
                return (client, client.session(summary))
            }
        }
        return nil
    }

    private func syncRemoteConnections() async {
        guard remoteEnabled, remote.accountSignedIn else { return }
        await remote.refreshDirectory()
        for client in remote.clients.values {
            await client.scene(sceneID, phase: .active)
            if client.ready {
                await client.refreshLists()
                await client.loadInbox()
            }
        }
        await remote.refreshBadge()
    }

    private func manualRefreshRemote() async {
        guard remote.accountSignedIn else { return }
        if !remoteEnabled { remoteEnabled = true }
        await remote.manualRefreshRemote(sceneID: sceneID)
    }

    private func updateRemotePhase(_ value: ScenePhase) async {
        guard remoteEnabled, remote.accountSignedIn else { return }
        remote.scene(sceneID, phase: value)
        for client in remote.clients.values {
            await client.scene(sceneID, phase: value)
        }
    }

    private func detachRemote() async {
        for client in remote.clients.values {
            await client.removeScene(sceneID)
        }
        remote.removeScene(sceneID)
    }

    /// Plain Markdown so the export reads well in any editor or chat.
    private var transcriptText: String {
        agent.messages.map { message in
            switch message.role {
            case .user: return "**我**\n\n" + message.text
            case .assistant: return "**miao**\n\n" + message.text
            case .tool: return "_[工具] " + (message.toolName ?? "tool") + "_"
            }
        }.joined(separator: "\n\n---\n\n")
    }

    private let bottom = "bottom"

    /// Pin the `List` to the bottom anchor without animation so self-sizing cells
    /// settle immediately without overshooting or blanking the viewport.
    private func pin(_ proxy: ScrollViewProxy) {
        guard followsLatest, !userDragging else { return }
        suppressUnpinUntil = Date().addingTimeInterval(0.45)
        var transaction = Transaction()
        transaction.disablesAnimations = true
        withTransaction(transaction) {
            proxy.scrollTo(bottom, anchor: .bottom)
        }
    }

    private func schedulePin(_ proxy: ScrollViewProxy, followUp: Bool = false) {
        guard followsLatest, !userDragging else { return }
        suppressUnpinUntil = Date().addingTimeInterval(followUp ? 0.75 : 0.45)
        pinTask?.cancel()
        pinTask = Task { @MainActor in
            await Task.yield()
            guard !Task.isCancelled else { return }
            pin(proxy)
            if followUp {
                try? await Task.sleep(for: .milliseconds(120))
                guard !Task.isCancelled else { return }
                if !isNearBottom || !bottomAnchorVisible {
                    pin(proxy)
                }
            }
        }
    }

    /// Coalesced streaming auto-scroll: skips `scrollTo` completely when the bottom
    /// is already visible on screen (avoiding 10Hz `UICollectionView` self-sizing
    /// jitter), and throttles pins to at most once every 220ms when a new line wraps.
    private func scheduleStreamingPin(_ proxy: ScrollViewProxy, force: Bool = false) {
        guard followsLatest, !userDragging else { return }
        if !force, #available(iOS 18.0, *), !hasOverflowBelow {
            return
        }
        suppressUnpinUntil = Date().addingTimeInterval(0.45)
        guard streamingPinTask == nil else { return }
        let elapsed = CFAbsoluteTimeGetCurrent() - lastStreamingPinAt
        let waitMs = elapsed >= 0.22 ? 40 : max(40, Int(((0.22 - elapsed) * 1000).rounded()))
        streamingPinTask = Task { @MainActor in
            defer { streamingPinTask = nil }
            try? await Task.sleep(for: .milliseconds(waitMs))
            guard !Task.isCancelled, followsLatest, !userDragging else { return }
            if !force, #available(iOS 18.0, *), !hasOverflowBelow {
                return
            }
            lastStreamingPinAt = CFAbsoluteTimeGetCurrent()
            pin(proxy)
        }
    }

    private func open() { withAnimation(drawerAnimation) { sidebarVisible = true } }
    private func close() { withAnimation(drawerAnimation) { sidebarVisible = false } }

    private var setup: some View {
        VStack(spacing: 14) {
            Spacer()
            Image(systemName: "iphone.gen3").font(.system(size: 44)).foregroundStyle(.secondary)
            Text("在这台手机上直接使用").font(.headline)
            Text("填一个模型服务商即可开始，不连接任何电脑。")
                .font(.footnote).foregroundStyle(.secondary).multilineTextAlignment(.center)
            Button("配置服务商") { configuring = true }
                .buttonStyle(.borderedProminent)
                .accessibilityIdentifier("localConfigure")
            Button {
                guidePresented = true
            } label: {
                Label("新手使用手册（安装与连电脑）", systemImage: "book.closed")
                    .font(.subheadline.weight(.medium))
            }
            .buttonStyle(.bordered)
            .accessibilityIdentifier("localUserGuide")
            Spacer()
        }
        .padding()
        .frame(maxWidth: .infinity)
    }

    /// Flattens messages into bounded chunk cells (~600 chars each) so every
    /// `UICollectionViewCell` inside `List` stays tiny, recycles smoothly, and
    /// never exceeds iOS's Metal texture size limits on long novel chats.
    private func flattenedLocalRows(from messages: [LocalMessage]) -> [LocalTranscriptRow] {
        var rows: [LocalTranscriptRow] = []
        rows.reserveCapacity(messages.count * 2)
        for (index, message) in messages.enumerated() {
            let showDivider = index > 0 && message.role == .user
            switch message.role {
            case .user:
                let attachedFiles = agent.attachedFiles(for: message)
                let hasMedia = !message.images.isEmpty || !attachedFiles.isEmpty
                if hasMedia {
                    rows.append(LocalTranscriptRow(
                        id: "\(message.id.uuidString):uh",
                        message: message,
                        kind: .userHeader(showDivider: showDivider, attachedFiles: attachedFiles)
                    ))
                }
                if !message.text.isEmpty {
                    let messageID = message.id.uuidString
                    let chunks = MarkdownChunkCache.shared.plainTextChunks(for: message.text)
                    for (chunkIdx, chunk) in chunks.enumerated() {
                        let position = BubbleSegmentPosition.position(at: chunkIdx, count: chunks.count)
                        rows.append(LocalTranscriptRow(
                            id: chunkIdx == 0 ? messageID : "\(messageID):u:\(chunkIdx)",
                            message: message,
                            kind: .userText(
                                chunk: chunk,
                                position: position,
                                isShortSingle: chunks.count == 1 && message.text.count <= 600,
                                showDivider: !hasMedia && showDivider && chunkIdx == 0
                            )
                        ))
                    }
                }
            case .assistant:
                let messageID = message.id.uuidString
                let chunks = message.text.isEmpty
                    ? []
                    : MarkdownChunkCache.shared.markdownChunks(for: message.text)
                for (chunkIdx, chunk) in chunks.enumerated() {
                    let position = BubbleSegmentPosition.position(at: chunkIdx, count: chunks.count)
                    rows.append(LocalTranscriptRow(
                        id: chunkIdx == 0 ? messageID : "\(messageID):a:\(chunkIdx)",
                        message: message,
                        kind: .assistantChunk(
                            chunk: chunk,
                            position: position,
                            isShortSingle: chunks.count == 1 && message.text.count <= 600
                        )
                    ))
                }
                _ = agent.workspaceFileRevision
                let generatedFiles = agent.generatedFiles(for: message)
                if !generatedFiles.isEmpty || !message.images.isEmpty || !message.text.isEmpty {
                    rows.append(LocalTranscriptRow(
                        id: "\(message.id.uuidString):af",
                        message: message,
                        kind: .assistantFooter(generatedFiles: generatedFiles)
                    ))
                }
            case .tool:
                break
            }
        }
        return rows
    }

    private var transcript: some View {
        let visibleMessages = agent.messages.filter { $0.role != .tool }
        let rows = flattenedLocalRows(from: visibleMessages)
        let lastAssistantID = visibleMessages.last(where: { $0.role == .assistant })?.id
        return ScrollViewReader { proxy in
            List {
                ForEach(rows) { row in
                    LocalTranscriptRowView(
                        row: row,
                        isCopied: copiedMessageID == row.message.id,
                        isLastAssistant: row.message.id == lastAssistantID,
                        isInlineSelecting: inlineSelectingRowID == row.id,
                        inlineTapPoint: inlineSelectingRowID == row.id ? inlineSelectingTapPoint : nil,
                        agent: agent,
                        onViewImage: { viewing = $0 },
                        onPreviewFile: { previewingLocalFile = $0 },
                        onSelectText: { selectingMessageText = $0 },
                        onBeginInlineSelect: { tapPoint in
                            dismissComposerToken &+= 1
                            var tx = Transaction()
                            tx.disablesAnimations = true
                            withTransaction(tx) {
                                inlineSelectingTapPoint = tapPoint
                                inlineSelectingRowID = row.id
                            }
                        },
                        onEndInlineSelect: {
                            if inlineSelectingRowID == row.id {
                                var tx = Transaction()
                                tx.disablesAnimations = true
                                withTransaction(tx) {
                                    inlineSelectingRowID = nil
                                    inlineSelectingTapPoint = nil
                                }
                            }
                        },
                        onAskAboutSelection: { selected in
                            let quoted = selected
                                .split(separator: "\n", omittingEmptySubsequences: false)
                                .map { "> \($0)" }
                                .joined(separator: "\n") + "\n\n"
                            pendingEditDraft = LocalEditDraftRequest(text: quoted, attachments: [])
                        },
                        onCopy: { id, text in
                            UIPasteboard.general.string = text
                            copiedMessageID = id
                            Task {
                                try? await Task.sleep(for: .seconds(1.5))
                                if copiedMessageID == id { copiedMessageID = nil }
                            }
                        },
                        onEditAndResend: { editAndResend($0) },
                        onRetryLast: { agent.retryLast() }
                    )
                    .equatable()
                    .id(row.id)
                    .listRowSeparator(.hidden)
                    .listRowBackground(Color.clear)
                    .listRowInsets(row.rowInsets)
                }
                LocalStreamingRows(
                    agent: agent,
                    busyLabel: localBusyLabel,
                    onOpenFile: { path in
                        if let local = agent.localDownloadedFile(for: path) {
                            previewingLocalFile = local
                        }
                    },
                    onGrow: { scheduleStreamingPin(proxy) }
                )
                if let error = agent.error {
                    VStack(alignment: .leading, spacing: 8) {
                        Text(error).font(.footnote).foregroundStyle(.red).textSelection(.enabled)
                        HStack(spacing: 16) {
                            if agent.canContinueLast {
                                Button { agent.continueLast() } label: {
                                    Label("继续生成", systemImage: "play.fill").font(.footnote.weight(.medium))
                                }
                                .buttonStyle(.borderless)
                                .disabled(agent.busy)
                            }
                            Button { agent.retryLast() } label: {
                                Label(agent.canContinueLast ? "重新生成" : "重试", systemImage: "arrow.clockwise")
                                    .font(.footnote)
                            }
                            .buttonStyle(.borderless)
                            .disabled(agent.busy)
                        }
                    }
                    .padding(10)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .background(Color.red.opacity(0.08), in: RoundedRectangle(cornerRadius: 8))
                    .listRowSeparator(.hidden)
                    .listRowBackground(Color.clear)
                    .listRowInsets(EdgeInsets(top: 6, leading: 16, bottom: 6, trailing: 16))
                }
                // A real anchor at the end scrolls past the last bubble, which
                // anchoring to a message cannot do while it grows.
                Color.clear
                    .frame(height: 1)
                    .id(bottom)
                    .listRowSeparator(.hidden)
                    .listRowBackground(Color.clear)
                    .listRowInsets(EdgeInsets(top: 0, leading: 0, bottom: 10, trailing: 0))
                    .onAppear {
                        bottomAnchorVisible = true
                        if #unavailable(iOS 18.0) {
                            if !followsLatest { followsLatest = true }
                        } else if isNearBottom && !followsLatest {
                            followsLatest = true
                        }
                    }
                    .onDisappear {
                        bottomAnchorVisible = false
                        if userDragging || Date() >= suppressUnpinUntil {
                            if followsLatest { followsLatest = false }
                        }
                    }
            }
            .listStyle(.plain)
            .scrollContentBackground(.hidden)
            .listSectionSpacing(0)
            .environment(\.defaultMinListRowHeight, 1)
            .background(Color(.systemBackground))
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .scrollDismissesKeyboard(.interactively)
            .simultaneousGesture(TapGesture().onEnded { dismissComposerToken &+= 1 })
            .modifier(
                TranscriptScrollTrackingModifier(
                    onDraggingChanged: { dragging in
                        userDragging = dragging
                        if dragging {
                            suppressUnpinUntil = .distantPast
                            pinTask?.cancel()
                            streamingPinTask?.cancel()
                            streamingPinTask = nil
                        }
                    },
                    onUserScrolledUp: {
                        if followsLatest { followsLatest = false }
                        pinTask?.cancel()
                        streamingPinTask?.cancel()
                        streamingPinTask = nil
                    },
                    onNearBottomChanged: { nearBottom in
                        isNearBottom = nearBottom
                        if nearBottom {
                            if bottomAnchorVisible && !followsLatest { followsLatest = true }
                        } else if userDragging || Date() >= suppressUnpinUntil {
                            if followsLatest { followsLatest = false }
                        }
                    },
                    onOverflowBelowChanged: { overflow in
                        hasOverflowBelow = overflow
                    },
                    onScrollIdle: {
                        if !bottomAnchorVisible || (!isNearBottom && Date() >= suppressUnpinUntil) {
                            if followsLatest { followsLatest = false }
                        } else if isNearBottom && bottomAnchorVisible && !followsLatest {
                            followsLatest = true
                        }
                    }
                )
            )
            .onChange(of: agent.currentID) { _, _ in
                resetComposerToken &+= 1
                inlineSelectingRowID = nil
                inlineSelectingTapPoint = nil
                liveAssistantIDs.removeAll()
                liveUserIDs.removeAll()
                streamingPinTask?.cancel()
                streamingPinTask = nil
                userDragging = false
                hasOverflowBelow = false
                isNearBottom = true
                bottomAnchorVisible = true
                followsLatest = true
                schedulePin(proxy, followUp: true)
            }
            .onChange(of: agent.messages.count) { _, _ in
                schedulePin(proxy, followUp: true)
            }
            .onChange(of: agent.busy) { _, busy in
                if busy {
                    schedulePin(proxy)
                }
            }
            .onChange(of: focusPinToken) { _, _ in
                inlineSelectingRowID = nil
                inlineSelectingTapPoint = nil
                followsLatest = true
                schedulePin(proxy, followUp: true)
            }
            .onAppear { schedulePin(proxy, followUp: true) }
            .overlay(alignment: .bottomTrailing) {
                if !followsLatest || (!bottomAnchorVisible && !agent.busy && Date() >= suppressUnpinUntil) {
                    Button {
                        userDragging = false
                        followsLatest = true
                        schedulePin(proxy, followUp: true)
                    } label: {
                        Label("跳到最新", systemImage: "arrow.down")
                            .font(.footnote).padding(.horizontal, 10).padding(.vertical, 6)
                            .background(.thinMaterial, in: Capsule())
                    }
                    .padding(.trailing, 12).padding(.bottom, 12)
                    .accessibilityIdentifier("localJumpLatest")
                }
            }
        }
    }

    private var localBusyLabel: String {
        if let transient = agent.transientStatus, !transient.isEmpty {
            return transient
        }
        if let lastTool = agent.messages.last, lastTool.role == .tool {
            let name = lastTool.toolName ?? ""
            return name.isEmpty ? "正在处理中…" : "正在调用 \(name)…"
        }
        return "正在思考…"
    }

    /// A tool the app has not been allowed to run yet: name it, show what it
    /// would touch, and let the owner decide.
    private func approvalCard(_ approval: LocalApproval) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            Label("需要你确认：\(approval.tool)", systemImage: "hand.raised")
                .font(.footnote.weight(.semibold))
            Text(approval.detail)
                .font(.system(.caption, design: .monospaced))
                .lineLimit(3).foregroundStyle(.secondary)
            HStack(spacing: 10) {
                Button("允许一次") { tap(); agent.resolve(true) }
                    .buttonStyle(.borderedProminent)
                    .accessibilityIdentifier("localApprove")
                Button("拒绝", role: .destructive) { agent.resolve(false) }
                    .buttonStyle(.bordered)
                    .accessibilityIdentifier("localDeny")
            }
        }
        .padding(10)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(.thinMaterial)
        .accessibilityIdentifier("localApproval")
    }

    private func completeLocalQuestion(answers: [[String]], rejected: Bool) {
        UINotificationFeedbackGenerator().notificationOccurred(.success)
        let summaryText = rejected
            ? "已跳过该提问"
            : {
                let joined = answers.flatMap { $0 }.joined(separator: "、")
                return joined.isEmpty ? "已提交回答" : "已提交回答：\(joined)"
            }()
        localQuestionSubmitted = true
        agent.resolveQuestion(answers: answers, rejected: rejected)
        dismissedLocalQuestionID = nil
        localQuestionNotice = summaryText
        Task {
            try? await Task.sleep(for: .milliseconds(320))
            activeLocalQuestion = nil
            localQuestionSubmitted = false
            try? await Task.sleep(for: .seconds(4))
            if localQuestionNotice == summaryText { localQuestionNotice = nil }
        }
    }

    private func pendingQuestionBar(_ request: QuestionPromptRequest) -> some View {
        Button {
            tap()
            activeLocalQuestion = request
        } label: {
            HStack(spacing: 8) {
                Image(systemName: "questionmark.circle.fill")
                    .font(.subheadline)
                    .foregroundStyle(Color.blue)
                Text(request.questions.first?.question ?? "miao 有待回答的提问")
                    .font(.footnote.weight(.medium))
                    .foregroundStyle(.primary)
                    .lineLimit(1)
                Spacer(minLength: 4)
                Text("打开提问")
                    .font(.caption.weight(.semibold))
                    .foregroundStyle(.white)
                    .padding(.horizontal, 10)
                    .padding(.vertical, 5)
                    .background(Color.blue, in: Capsule())
            }
            .padding(.horizontal, 14)
            .padding(.vertical, 10)
            .background(Color.blue.opacity(0.10), in: RoundedRectangle(cornerRadius: 16, style: .continuous))
            .overlay(
                RoundedRectangle(cornerRadius: 16, style: .continuous)
                    .strokeBorder(Color.blue.opacity(0.22), lineWidth: 0.75)
            )
            .padding(.horizontal, 12)
            .padding(.top, 4)
        }
        .buttonStyle(.plain)
    }

    private func tap() {
        guard hapticsEnabled else { return }
        UIImpactFeedbackGenerator(style: .light).impactOccurred()
    }

    private func editAndResend(_ message: LocalMessage) {
        resetComposerToken &+= 1
        tap()
        let targetID = message.id
        // Wait briefly for the UIKit context menu to dismiss before removing its
        // source bubble so SwiftUI does not cancel composer focus.
        Task { @MainActor in
            try? await Task.sleep(for: .milliseconds(160))
            guard let restored = agent.rewind(before: targetID) else { return }
            pendingEditDraft = LocalEditDraftRequest(
                text: restored.text,
                attachments: restored.attachments
            )
        }
    }
}

private struct LocalEditDraftRequest: Equatable {
    let id = UUID()
    let text: String
    let attachments: [ComposerAttachment]
}

private struct LocalTranscriptRow: Identifiable, Equatable {
    let id: String
    let message: LocalMessage
    let kind: Kind

    enum Kind: Equatable {
        case userHeader(showDivider: Bool, attachedFiles: [RemoteDownloadedFile])
        case userText(chunk: String, position: BubbleSegmentPosition, isShortSingle: Bool, showDivider: Bool)
        case assistantChunk(chunk: String, position: BubbleSegmentPosition, isShortSingle: Bool)
        case assistantFooter(generatedFiles: [RemoteDownloadedFile])
    }

    var rowInsets: EdgeInsets {
        switch kind {
        case .userHeader(let showDivider, _):
            return EdgeInsets(top: showDivider ? 10 : 7, leading: 16, bottom: 4, trailing: 16)
        case .userText(_, let position, _, let showDivider):
            switch position {
            case .single:
                return EdgeInsets(top: showDivider ? 10 : 7, leading: 16, bottom: 7, trailing: 16)
            case .top:
                return EdgeInsets(top: showDivider ? 10 : 7, leading: 16, bottom: 0, trailing: 16)
            case .middle:
                return EdgeInsets(top: 0, leading: 16, bottom: 0, trailing: 16)
            case .bottom:
                return EdgeInsets(top: 0, leading: 16, bottom: 7, trailing: 16)
            }
        case .assistantChunk(_, let position, _):
            switch position {
            case .single:
                return EdgeInsets(top: 7, leading: 16, bottom: 3, trailing: 16)
            case .top:
                return EdgeInsets(top: 7, leading: 16, bottom: 0, trailing: 16)
            case .middle:
                return EdgeInsets(top: 0, leading: 16, bottom: 0, trailing: 16)
            case .bottom:
                return EdgeInsets(top: 0, leading: 16, bottom: 3, trailing: 16)
            }
        case .assistantFooter:
            return EdgeInsets(top: 3, leading: 16, bottom: 7, trailing: 16)
        }
    }
}

/// Isolated `Equatable` transcript cell so `List` (`UICollectionView`) recycles
/// small bounded chunks and skips diffing unchanged cells.
@MainActor
private struct LocalTranscriptRowView: View, Equatable {
    let row: LocalTranscriptRow
    let isCopied: Bool
    let isLastAssistant: Bool
    let isInlineSelecting: Bool
    let inlineTapPoint: CGPoint?
    let agent: LocalAgent
    let onViewImage: (String) -> Void
    let onPreviewFile: (RemoteDownloadedFile) -> Void
    let onSelectText: (String) -> Void
    let onBeginInlineSelect: (CGPoint) -> Void
    let onEndInlineSelect: () -> Void
    let onAskAboutSelection: (String) -> Void
    let onCopy: (UUID, String) -> Void
    let onEditAndResend: (LocalMessage) -> Void
    let onRetryLast: () -> Void

    nonisolated static func == (lhs: Self, rhs: Self) -> Bool {
        lhs.row == rhs.row
            && lhs.isCopied == rhs.isCopied
            && lhs.isLastAssistant == rhs.isLastAssistant
            && lhs.isInlineSelecting == rhs.isInlineSelecting
            && lhs.inlineTapPoint == rhs.inlineTapPoint
    }

    var body: some View {
        switch row.kind {
        case .userHeader(let showDivider, let attachedFiles):
            VStack(alignment: .leading, spacing: 12) {
                if showDivider {
                    Divider().opacity(0.35).padding(.vertical, 6)
                }
                HStack {
                    Spacer(minLength: 40)
                    VStack(alignment: .trailing, spacing: 6) {
                        if !row.message.images.isEmpty {
                            userImagesView(row.message.images)
                        }
                        if !attachedFiles.isEmpty {
                            LocalFileCardList(files: attachedFiles, onPreview: onPreviewFile)
                                .frame(maxWidth: 270, alignment: .trailing)
                        }
                    }
                }
            }
        case .userText(let chunk, let position, let isShortSingle, let showDivider):
            VStack(alignment: .leading, spacing: 12) {
                if showDivider {
                    Divider().opacity(0.35).padding(.vertical, 6)
                }
                VStack(alignment: .trailing, spacing: 4) {
                    HStack {
                        Spacer(minLength: 40)
                        InlineSelectableTextView(
                            text: chunk,
                            font: .preferredFont(forTextStyle: .body),
                            scalesWithDynamicType: true,
                            textColor: .white,
                            tintColor: .white,
                            renderMarkdown: false,
                            passiveAlwaysSelectable: true,
                            onAskAboutSelection: onAskAboutSelection
                        )
                        .fixedSize(horizontal: false, vertical: true)
                        .modifier(
                            UserBubbleSegmentBackground(
                                position: position,
                                isShortSingle: isShortSingle,
                                verticalPadding: 10
                            )
                        )
                        .contextMenu {
                            Button { UIPasteboard.general.string = row.message.text } label: {
                                Label("复制", systemImage: "doc.on.doc")
                            }
                            Button { onSelectText(row.message.text) } label: {
                                Label("选择文本", systemImage: "text.cursor")
                            }
                            Button {
                                onEditAndResend(row.message)
                            } label: { Label("编辑后重发", systemImage: "pencil") }
                        }
                    }
                }
            }
        case .assistantChunk(let chunk, let position, let isShortSingle):
            let useNativeAlwaysSelectable = LocalMarkdown.canRenderNatively(chunk)
            VStack(alignment: .leading, spacing: 4) {
                HStack(alignment: .top, spacing: 0) {
                    if useNativeAlwaysSelectable {
                        InlineSelectableTextView(
                            text: chunk,
                            font: .systemFont(ofSize: 16),
                            scalesWithDynamicType: false,
                            textColor: .label,
                            tintColor: .systemBlue,
                            renderMarkdown: true,
                            passiveAlwaysSelectable: true,
                            onOpenFileURL: { url in
                                if let local = agent.localDownloadedFile(for: url.path) {
                                    onPreviewFile(local)
                                }
                            },
                            onAskAboutSelection: onAskAboutSelection
                        )
                        .fixedSize(horizontal: false, vertical: true)
                        .modifier(
                            AssistantBubbleSegmentBackground(
                                position: position,
                                isShortSingle: isShortSingle
                            )
                        )
                    } else {
                        Group {
                            if isInlineSelecting {
                                InlineSelectableTextView(
                                    text: chunk,
                                    font: .systemFont(ofSize: 16),
                                    scalesWithDynamicType: false,
                                    textColor: .label,
                                    tintColor: .systemBlue,
                                    renderMarkdown: true,
                                    passiveAlwaysSelectable: false,
                                    initialTapPoint: inlineTapPoint,
                                    onOpenFileURL: { url in
                                        if let local = agent.localDownloadedFile(for: url.path) {
                                            onPreviewFile(local)
                                        }
                                    },
                                    onAskAboutSelection: onAskAboutSelection,
                                    onDismissOutside: onEndInlineSelect
                                )
                                .fixedSize(horizontal: false, vertical: true)
                            } else {
                                MarkdownChunkView(text: chunk)
                                    .equatable()
                                    .environment(\.openURL, OpenURLAction { url in
                                        guard url.scheme?.lowercased() == "file" else {
                                            return .systemAction
                                        }
                                        if let local = agent.localDownloadedFile(for: url.path) {
                                            onPreviewFile(local)
                                        }
                                        return .handled
                                    })
                            }
                        }
                        .contentShape(Rectangle())
                        .onTapGesture(count: 2) { location in
                            if !isInlineSelecting {
                                onBeginInlineSelect(location)
                            }
                        }
                        .modifier(
                            AssistantBubbleSegmentBackground(
                                position: position,
                                isShortSingle: isShortSingle
                            )
                        )
                    }
                    Spacer(minLength: 40)
                }
            }
            .contextMenu {
                Button { UIPasteboard.general.string = row.message.text } label: {
                    Label("复制回答", systemImage: "doc.on.doc")
                }
                Button { onSelectText(row.message.text) } label: {
                    Label("选择文本", systemImage: "text.cursor")
                }
                if isLastAssistant {
                    Button { onRetryLast() } label: {
                        Label("重新生成", systemImage: "arrow.clockwise")
                    }
                }
            }
        case .assistantFooter(let generatedFiles):
            VStack(alignment: .leading, spacing: 6) {
                if !row.message.images.isEmpty {
                    HStack(alignment: .top, spacing: 0) {
                        assistantImagesView(row.message.images, generatedFiles: generatedFiles)
                            .padding(.leading, 8)
                        Spacer(minLength: 40)
                    }
                }
                if !generatedFiles.isEmpty {
                    HStack(alignment: .top, spacing: 0) {
                        LocalFileCardList(files: generatedFiles, onPreview: onPreviewFile)
                            .padding(.leading, 8)
                        Spacer(minLength: 40)
                    }
                }
                if !row.message.text.isEmpty {
                    HStack(spacing: 14) {
                        Button {
                            onCopy(row.message.id, row.message.text)
                        } label: {
                            Label(
                                isCopied ? "已复制" : "复制",
                                systemImage: isCopied ? "checkmark" : "doc.on.doc"
                            )
                        }
                        .buttonStyle(.borderless)
                        Button {
                            onSelectText(row.message.text)
                        } label: {
                            Label("选择文本", systemImage: "text.cursor")
                        }
                        .buttonStyle(.borderless)
                    }
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .padding(.leading, 14)
                }
            }
        }
    }

    @ViewBuilder
    private func assistantImagesView(_ images: [String], generatedFiles: [RemoteDownloadedFile]) -> some View {
        let imageFiles = generatedFiles.filter(\.isImage)
        let hasDirectMatch = imageFiles.count == images.count && !imageFiles.isEmpty
        let imagePathHints = row.message.files.filter { path in
            let ext = (path as NSString).pathExtension.lowercased()
            return ["png", "jpg", "jpeg", "webp", "gif", "heic"].contains(ext)
        }
        if images.count == 1, let encoded = images.first,
           let data = Data(base64Encoded: encoded), let image = UIImage(data: data) {
            let ratio = max(0.6, min(1.8, image.size.width / max(1, image.size.height)))
            Image(uiImage: image)
                .resizable()
                .scaledToFill()
                .frame(maxWidth: 240)
                .aspectRatio(ratio, contentMode: .fit)
                .clipShape(RoundedRectangle(cornerRadius: 14, style: .continuous))
                .overlay(
                    RoundedRectangle(cornerRadius: 14, style: .continuous)
                        .stroke(Color.primary.opacity(0.08), lineWidth: 0.75)
                )
                .onTapGesture {
                    if hasDirectMatch, let file = imageFiles.first {
                        onPreviewFile(file)
                    } else if let materialized = agent.materializeInlineImageFile(
                        messageID: row.message.id,
                        index: 0,
                        base64: encoded,
                        preferredName: imagePathHints.first
                    ) {
                        onPreviewFile(materialized)
                    } else {
                        onViewImage(encoded)
                    }
                }
        } else {
            let columns = Array(repeating: GridItem(.fixed(112), spacing: 6), count: 2)
            LazyVGrid(columns: columns, alignment: .leading, spacing: 6) {
                ForEach(Array(images.enumerated()), id: \.offset) { idx, encoded in
                    if let data = Data(base64Encoded: encoded), let image = UIImage(data: data) {
                        Image(uiImage: image)
                            .resizable()
                            .scaledToFill()
                            .frame(width: 112, height: 112)
                            .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
                            .overlay(
                                RoundedRectangle(cornerRadius: 12, style: .continuous)
                                    .stroke(Color.primary.opacity(0.08), lineWidth: 0.75)
                            )
                            .onTapGesture {
                                if hasDirectMatch, idx < imageFiles.count {
                                    onPreviewFile(imageFiles[idx])
                                } else if let materialized = agent.materializeInlineImageFile(
                                    messageID: row.message.id,
                                    index: idx,
                                    base64: encoded,
                                    preferredName: idx < imagePathHints.count ? imagePathHints[idx] : nil
                                ) {
                                    onPreviewFile(materialized)
                                } else {
                                    onViewImage(encoded)
                                }
                            }
                    }
                }
            }
            .frame(maxWidth: 236, alignment: .leading)
        }
    }

    @ViewBuilder
    private func userImagesView(_ images: [String]) -> some View {
        if images.count <= 3 {
            HStack(spacing: 6) {
                ForEach(Array(images.enumerated()), id: \.offset) { _, encoded in
                    if let data = Data(base64Encoded: encoded), let image = UIImage(data: data) {
                        Image(uiImage: image).resizable().scaledToFill()
                            .frame(width: 72, height: 72)
                            .clipShape(RoundedRectangle(cornerRadius: 10))
                            .onTapGesture { onViewImage(encoded) }
                    }
                }
            }
        } else {
            let columns = Array(repeating: GridItem(.fixed(72), spacing: 6), count: 3)
            LazyVGrid(columns: columns, alignment: .trailing, spacing: 6) {
                ForEach(Array(images.enumerated()), id: \.offset) { _, encoded in
                    if let data = Data(base64Encoded: encoded), let image = UIImage(data: data) {
                        Image(uiImage: image).resizable().scaledToFill()
                            .frame(width: 72, height: 72)
                            .clipShape(RoundedRectangle(cornerRadius: 10))
                            .onTapGesture { onViewImage(encoded) }
                    }
                }
            }
            .frame(maxWidth: 230, alignment: .trailing)
        }
    }
}

/// Self-contained composer for `LocalView`. Owns `draft`, `focused`, `attachments`,
/// and `speech` locally so every keystroke re-evaluates only this tiny view and
/// never touches the conversation transcript above it.
@MainActor
private struct LocalComposerView: View {
    let agent: LocalAgent
    let tint: Color
    let hapticsEnabled: Bool
    let dismissToken: Int
    let resetToken: Int
    let editDraft: LocalEditDraftRequest?
    let onConfigure: () -> Void
    let onFocusOpened: () -> Void
    let onSend: (String, [ComposerAttachment]) -> Void

    @State private var draft = ""
    @State private var picked: [PhotosPickerItem] = []
    @State private var attachments: [ComposerAttachment] = []
    @State private var photosPresented = false
    @State private var fileImporterPresented = false
    @State private var loadingMedia = false
    @State private var attachmentNotice: String?
    @State private var speech = SpeechInput()
    @State private var stopTapCooldownUntil: Date = .distantPast
    @FocusState private var focused: Bool

    var body: some View {
        VStack(spacing: 6) {
            if speech.active {
                VoiceInputPanel(speech: speech, tint: tint,
                                onCancel: cancelDictation, onFinish: finishDictation)
                    .transition(.move(edge: .bottom).combined(with: .opacity))
            }
            VoiceInputNotice(speech: speech)
            if let attachmentNotice {
                HStack(spacing: 6) {
                    Image(systemName: "exclamationmark.triangle.fill")
                        .font(.caption)
                        .foregroundStyle(.orange)
                    Text(attachmentNotice)
                        .font(.caption)
                        .foregroundStyle(.secondary)
                    Spacer()
                    Button { self.attachmentNotice = nil } label: {
                        Image(systemName: "xmark")
                            .font(.caption2)
                            .foregroundStyle(.secondary)
                    }
                    .buttonStyle(.plain)
                }
                .padding(.horizontal, 12)
            }
            if !attachments.isEmpty || loadingMedia {
                ScrollView(.horizontal, showsIndicators: false) {
                    HStack(spacing: 8) {
                        ForEach(attachments) { item in
                            localAttachmentChip(for: item)
                        }
                        if loadingMedia {
                            HStack(spacing: 6) {
                                ProgressView().controlSize(.small)
                                Text("正在准备附件…")
                                    .font(.caption2)
                                    .foregroundStyle(.secondary)
                            }
                            .padding(.horizontal, 10)
                            .frame(height: 56)
                            .background(Color.secondary.opacity(0.12), in: RoundedRectangle(cornerRadius: 8))
                        }
                    }
                    .padding(.horizontal, 12)
                }
            }
            VStack(spacing: 10) {
                TextField("说点什么…", text: $draft, axis: .vertical)
                    .lineLimit(1...6)
                    .font(.body)
                    .textFieldStyle(.plain)
                    .focused($focused)
                    .disabled(!agent.ready || speech.active)
                    .padding(.horizontal, 2)
                    .accessibilityIdentifier("localInput")

                HStack(spacing: 8) {
                    Menu {
                        Button { photosPresented = true } label: {
                            Label("选择照片或视频", systemImage: "photo.on.rectangle")
                        }
                        Button { fileImporterPresented = true } label: {
                            Label("选择文件", systemImage: "doc")
                        }
                    } label: {
                        Image(systemName: "plus")
                            .font(.system(size: 19, weight: .medium))
                            .foregroundStyle(.primary)
                            .frame(width: 32, height: 32)
                    }
                    .disabled(speech.active)
                    .accessibilityIdentifier("localAttach")
                    .accessibilityLabel("添加附件")

                    Spacer(minLength: 4)

                    if !agent.provider.model.isEmpty, !speech.active {
                        Button { onConfigure() } label: {
                            HStack(spacing: 4) {
                                Image(systemName: "cpu")
                                    .font(.caption2)
                                Text(agent.composerModelLabel)
                                    .font(.caption.weight(.medium))
                                    .lineLimit(1)
                                    .truncationMode(.tail)
                            }
                            .foregroundStyle(Color.primary.opacity(0.78))
                            .padding(.horizontal, 8)
                            .padding(.vertical, 5)
                            .background(Color.primary.opacity(0.06), in: Capsule())
                        }
                        .frame(maxWidth: 195, alignment: .trailing)
                        .buttonStyle(.plain)
                        .accessibilityLabel("切换本地模型")
                    }

                    if !speech.active {
                        SpeechMicButton(speech: speech, identifier: "localDictate", action: startDictation)
                    }

                    if agent.busy {
                        Button {
                            stopTapCooldownUntil = Date().addingTimeInterval(0.45)
                            speech.stop()
                            loadingMedia = false
                            tap()
                            agent.stop()
                        } label: {
                            Image(systemName: "stop.fill")
                                .font(.system(size: 13, weight: .bold))
                                .foregroundStyle(.white)
                                .frame(width: 34, height: 34)
                                .background(tint, in: Circle())
                        }
                        .buttonStyle(.plain)
                        .accessibilityIdentifier("localStop")
                        .accessibilityLabel("停止生成")
                    } else if !speech.active {
                        let hasPayload = !draft.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || !attachments.isEmpty
                        if hasPayload {
                            Button { send() } label: {
                                Image(systemName: "arrow.up")
                                    .font(.system(size: 16, weight: .bold))
                                    .foregroundStyle(.white)
                                    .frame(width: 34, height: 34)
                                    .background(agent.ready && !loadingMedia ? tint : Color.secondary.opacity(0.35), in: Circle())
                            }
                            .buttonStyle(.plain)
                            .disabled(!agent.ready || loadingMedia)
                            .accessibilityIdentifier("localSend")
                            .accessibilityLabel("发送")
                        } else {
                            Button(action: startDictation) {
                                Image(systemName: "waveform")
                                    .font(.system(size: 15, weight: .semibold))
                                    .foregroundStyle(.white)
                                    .frame(width: 34, height: 34)
                                    .background(tint, in: Circle())
                            }
                            .buttonStyle(.plain)
                            .disabled(speech.requesting)
                            .accessibilityLabel("语音对话输入")
                        }
                    }
                }
            }
            .padding(.horizontal, 14)
            .padding(.top, 12)
            .padding(.bottom, 10)
            .background(drawerSurface, in: RoundedRectangle(cornerRadius: 24, style: .continuous))
            .overlay(
                RoundedRectangle(cornerRadius: 24, style: .continuous)
                    .strokeBorder(Color.primary.opacity(0.08), lineWidth: 0.75)
            )
        }
        .padding(.horizontal, 12).padding(.top, 4).padding(.bottom, 6)
        .animation(.snappy(duration: 0.22), value: speech.active)
        .onChange(of: focused) { _, active in
            if active { onFocusOpened() }
        }
        .onChange(of: dismissToken) { _, _ in
            focused = false
            speech.stop()
        }
        .onChange(of: resetToken) { _, _ in
            speech.stop()
            loadingMedia = false
            attachmentNotice = nil
        }
        .onChange(of: editDraft?.id) { _, _ in
            guard let editDraft else { return }
            speech.stop()
            loadingMedia = false
            attachmentNotice = nil
            draft = editDraft.text
            attachments = editDraft.attachments
            picked = []
            Task { @MainActor in
                try? await Task.sleep(for: .milliseconds(80))
                focused = true
            }
        }
        .onChange(of: picked) { _, items in
            guard !items.isEmpty else { return }
            Task { await loadPickedMedia(items) }
        }
        .photosPicker(
            isPresented: $photosPresented,
            selection: $picked,
            maxSelectionCount: 20,
            matching: .any(of: [.images, .videos]),
            preferredItemEncoding: .current
        )
        .fileImporter(isPresented: $fileImporterPresented, allowedContentTypes: [.item], allowsMultipleSelection: true) { result in
            if case .success(let urls) = result {
                Task { await loadPickedFiles(urls) }
            }
        }
    }

    private func tap() {
        guard hapticsEnabled else { return }
        UIImpactFeedbackGenerator(style: .light).impactOccurred()
    }

    private func localAttachmentChip(for item: ComposerAttachment) -> some View {
        ZStack(alignment: .topTrailing) {
            if let image = item.image {
                ZStack {
                    Image(uiImage: image)
                        .resizable().scaledToFill()
                        .frame(width: 56, height: 56)
                        .clipShape(RoundedRectangle(cornerRadius: 8))
                    if item.isVideo {
                        Image(systemName: "play.fill")
                            .font(.system(size: 14, weight: .semibold))
                            .foregroundStyle(.white)
                            .frame(width: 24, height: 24)
                            .background(.black.opacity(0.55), in: Circle())
                    }
                }
            } else {
                VStack(alignment: .leading, spacing: 2) {
                    Image(systemName: item.isVideo ? "video.fill" : "doc.fill")
                        .font(.caption)
                        .foregroundStyle(tint)
                    Text(item.name)
                        .font(.caption2)
                        .lineLimit(1)
                    Text(ByteCountFormatter.string(fromByteCount: item.byteSize, countStyle: .file))
                        .font(.caption2)
                        .foregroundStyle(.secondary)
                }
                .padding(8)
                .frame(width: 116, height: 56, alignment: .leading)
                .background(Color.secondary.opacity(0.12), in: RoundedRectangle(cornerRadius: 8))
            }
            Button {
                attachments.removeAll { $0.id == item.id }
                if item.isTemporaryFile, let fileURL = item.fileURL {
                    try? FileManager.default.removeItem(at: fileURL)
                }
            } label: {
                Image(systemName: "xmark.circle.fill")
                    .foregroundStyle(.white, .black.opacity(0.55))
            }
            .padding(2)
            .accessibilityLabel("移除附件 \(item.name)")
        }
    }

    private func loadPickedMedia(_ items: [PhotosPickerItem]) async {
        picked = []
        attachmentNotice = nil
        let maxCount = 20
        let maxBytes: Int64 = 200 * 1024 * 1024
        let capacity = max(0, maxCount - attachments.count)
        guard capacity > 0 else {
            attachmentNotice = "单次最多添加 \(maxCount) 个附件"
            return
        }
        loadingMedia = true
        defer { loadingMedia = false }
        var failedCount = 0
        var sizeExceeded = false

        for item in items.prefix(capacity) {
            guard attachments.count < maxCount else { break }
            let isVideo = item.supportedContentTypes.contains {
                $0.conforms(to: .movie) || $0.conforms(to: .video)
            }
            if isVideo {
                switch await loadPickedVideo(from: item, index: attachments.count + 1, maxBytes: maxBytes) {
                case .loaded(let attachment):
                    attachments.append(attachment)
                case .tooLarge:
                    sizeExceeded = true
                case .failed:
                    failedCount += 1
                }
                continue
            }
            if let data = try? await item.loadTransferable(type: Data.self),
               let jpeg = await Task.detached(priority: .userInitiated, operation: {
                   Self.downscaledLocalJPEG(data)
               }).value {
                attachments.append(ComposerAttachment(
                    id: UUID(),
                    name: "图片 \(attachments.count + 1).jpg",
                    mimeType: "image/jpeg",
                    data: jpeg
                ))
            } else {
                switch await loadPickedVideo(from: item, index: attachments.count + 1, maxBytes: maxBytes) {
                case .loaded(let attachment):
                    attachments.append(attachment)
                case .tooLarge:
                    sizeExceeded = true
                case .failed:
                    failedCount += 1
                }
            }
        }
        if sizeExceeded {
            attachmentNotice = "本机聊天单个视频或文件不能超过 200MB"
        } else if failedCount > 0 {
            attachmentNotice = "无法读取部分所选照片或视频"
        } else if items.count > capacity {
            attachmentNotice = "单次最多添加 \(maxCount) 个附件，已保留前 \(maxCount) 个"
        }
    }

    private enum LocalVideoLoadResult: Sendable {
        case loaded(ComposerAttachment)
        case tooLarge
        case failed
    }

    private func loadPickedVideo(from item: PhotosPickerItem, index: Int, maxBytes: Int64) async -> LocalVideoLoadResult {
        guard let movie = try? await item.loadTransferable(type: PickedMovie.self) else {
            return .failed
        }
        let size = (try? movie.url.resourceValues(forKeys: [.fileSizeKey]).fileSize).map(Int64.init) ?? 0
        guard size > 0 else {
            try? FileManager.default.removeItem(at: movie.url)
            return .failed
        }
        guard size <= maxBytes else {
            try? FileManager.default.removeItem(at: movie.url)
            return .tooLarge
        }
        let ext = Self.localVideoExtension(url: movie.url, contentTypes: item.supportedContentTypes)
        let name = Self.localVideoDisplayName(original: movie.originalFilename, ext: ext, fallbackIndex: index)
        let mime = UTType(filenameExtension: ext)?.preferredMIMEType
            ?? item.supportedContentTypes.first(where: { $0.conforms(to: .movie) || $0.conforms(to: .video) })?.preferredMIMEType
            ?? "video/quicktime"
        let thumb = await Self.localVideoThumbnailJPEG(for: movie.url)
        return .loaded(ComposerAttachment(
            id: UUID(),
            name: name,
            mimeType: mime,
            data: Data(),
            fileURL: movie.url,
            byteSize: size,
            thumbnailData: thumb,
            isTemporaryFile: true
        ))
    }

    private func loadPickedFiles(_ urls: [URL]) async {
        attachmentNotice = nil
        let maxCount = 20
        let maxBytes: Int64 = 200 * 1024 * 1024
        let capacity = max(0, maxCount - attachments.count)
        guard capacity > 0 else {
            attachmentNotice = "单次最多添加 \(maxCount) 个附件"
            return
        }
        loadingMedia = true
        defer { loadingMedia = false }
        var sizeExceeded = false
        var failedCount = 0

        for url in urls.prefix(capacity) {
            guard attachments.count < maxCount else { break }
            let staged = await Self.stagePickedFile(url, maxBytes: maxBytes)
            switch staged {
            case .loaded(let attachment):
                attachments.append(attachment)
            case .tooLarge:
                sizeExceeded = true
            case .failed:
                failedCount += 1
            }
        }
        if sizeExceeded {
            attachmentNotice = "本机聊天单个文件不能超过 200MB"
        } else if failedCount > 0 {
            attachmentNotice = "无法读取部分所选文件"
        } else if urls.count > capacity {
            attachmentNotice = "单次最多添加 \(maxCount) 个附件，已保留前 \(maxCount) 个"
        }
    }

    private nonisolated static func stagePickedFile(_ url: URL, maxBytes: Int64) async -> LocalVideoLoadResult {
        let scoped = url.startAccessingSecurityScopedResource()
        defer { if scoped { url.stopAccessingSecurityScopedResource() } }
        let size = (try? url.resourceValues(forKeys: [.fileSizeKey]).fileSize).map(Int64.init) ?? 0
        guard size > 0 else { return .failed }
        guard size <= maxBytes else { return .tooLarge }

        let name = url.lastPathComponent.isEmpty ? "file.bin" : url.lastPathComponent
        let mime = UTType(filenameExtension: url.pathExtension)?.preferredMIMEType ?? "application/octet-stream"

        if mime.hasPrefix("image/"), let raw = try? Data(contentsOf: url), let jpeg = downscaledLocalJPEG(raw) {
            return .loaded(ComposerAttachment(
                id: UUID(),
                name: name,
                mimeType: "image/jpeg",
                data: jpeg
            ))
        }

        let caches = FileManager.default.urls(for: .cachesDirectory, in: .userDomainMask)[0]
        let dir = caches.appendingPathComponent("LocalPickedFiles", isDirectory: true)
        do {
            try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
            let ext = url.pathExtension
            let stagedName = ext.isEmpty ? UUID().uuidString : "\(UUID().uuidString).\(ext)"
            let stagedURL = dir.appendingPathComponent(stagedName)
            try FileManager.default.copyItem(at: url, to: stagedURL)
            let thumb: Data? = mime.hasPrefix("video/") ? await localVideoThumbnailJPEG(for: stagedURL) : nil
            return .loaded(ComposerAttachment(
                id: UUID(),
                name: name,
                mimeType: mime,
                data: Data(),
                fileURL: stagedURL,
                byteSize: size,
                thumbnailData: thumb,
                isTemporaryFile: true
            ))
        } catch {
            return .failed
        }
    }

    private nonisolated static func localVideoExtension(url: URL, contentTypes: [UTType]) -> String {
        let urlExt = url.pathExtension.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        if !urlExt.isEmpty { return urlExt }
        if let typeExt = contentTypes.first(where: { $0.conforms(to: .movie) || $0.conforms(to: .video) })?.preferredFilenameExtension,
           !typeExt.isEmpty {
            return typeExt.lowercased()
        }
        return "mov"
    }

    private nonisolated static func localVideoDisplayName(original: String, ext: String, fallbackIndex: Int) -> String {
        let stem = URL(fileURLWithPath: original).deletingPathExtension().lastPathComponent
            .trimmingCharacters(in: .whitespacesAndNewlines)
        if stem.isEmpty || UUID(uuidString: stem) != nil {
            return "视频 \(fallbackIndex).\(ext)"
        }
        return "\(stem).\(ext)"
    }

    private nonisolated static func localVideoThumbnailJPEG(for url: URL) async -> Data? {
        let asset = AVURLAsset(url: url)
        let generator = AVAssetImageGenerator(asset: asset)
        generator.appliesPreferredTrackTransform = true
        generator.maximumSize = CGSize(width: 240, height: 240)
        guard let result = try? await generator.image(at: .zero) else { return nil }
        return UIImage(cgImage: result.image).jpegData(compressionQuality: 0.7)
    }

    private nonisolated static func downscaledLocalJPEG(_ raw: Data) -> Data? {
        guard let image = UIImage(data: raw) else { return nil }
        let maximum: CGFloat = 1280
        let pixelWidth = image.size.width * image.scale
        let pixelHeight = image.size.height * image.scale
        let longest = max(pixelWidth, pixelHeight)
        guard longest > 0 else { return nil }
        let scale = min(1, maximum / longest)
        let size = CGSize(width: max(1, (pixelWidth * scale).rounded()),
                          height: max(1, (pixelHeight * scale).rounded()))
        let format = UIGraphicsImageRendererFormat()
        format.scale = 1
        let resized = UIGraphicsImageRenderer(size: size, format: format).image { _ in
            image.draw(in: CGRect(origin: .zero, size: size))
        }
        return resized.jpegData(compressionQuality: 0.72)
    }

    private func startDictation() {
        guard Date() >= stopTapCooldownUntil else { return }
        focused = false
        UIImpactFeedbackGenerator(style: .light).impactOccurred()
        Task { await speech.start(text: draft, locale: speech.localeIdentifier) { expected, value in
            guard draft == expected else { return false }
            draft = value
            return true
        } }
    }

    private func finishDictation() {
        speech.stop()
        UIImpactFeedbackGenerator(style: .light).impactOccurred()
        UIAccessibility.post(notification: .announcement, argument: "听写已结束，文字保留在输入框")
    }

    private func cancelDictation() {
        speech.cancel { draft = $0 }
        UIAccessibility.post(notification: .announcement, argument: "已取消听写，恢复原草稿")
    }

    private func send() {
        speech.stop()
        let text = draft
        let pendingAttachments = attachments
        draft = ""
        attachments = []
        picked = []
        attachmentNotice = nil
        tap()
        onSend(text, pendingAttachments)
        DispatchQueue.main.async { draft = "" }
    }
}

private struct LocalConfigView: View {
    @Bindable var agent: LocalAgent
    var onOpenBalance: (() -> Void)? = nil
    @Environment(\.dismiss) private var dismiss
    @Environment(\.colorScheme) private var colorScheme
    @State private var editing: LocalProvider?
    @State private var mcp = ""
    @State private var mcpExpanded = false

    private struct ProviderGroup: Identifiable {
        let key: String
        let displayName: String
        let baseURL: String
        let items: [LocalProvider]
        var id: String { key }
    }

    private func groupKey(for item: LocalProvider) -> String {
        let url = item.baseURL.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        if !url.isEmpty { return url }
        let name = item.name.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        return name.isEmpty ? item.id.uuidString : name
    }

    private func displayName(for item: LocalProvider) -> String {
        let name = item.name.trimmingCharacters(in: .whitespacesAndNewlines)
        if !name.isEmpty { return name }
        if let preset = LocalPresets.all.first(where: { $0.baseURL.caseInsensitiveCompare(item.baseURL) == .orderedSame }) {
            return preset.name
        }
        return item.model.isEmpty ? "未命名服务商" : item.model
    }

    private var providerGroups: [ProviderGroup] {
        var order: [String] = []
        var grouped: [String: [LocalProvider]] = [:]
        for item in agent.providers {
            let key = groupKey(for: item)
            if grouped[key] == nil {
                order.append(key)
                grouped[key] = []
            }
            grouped[key]?.append(item)
        }
        return order.compactMap { key in
            guard let items = grouped[key], let first = items.first else { return nil }
            return ProviderGroup(
                key: key,
                displayName: displayName(for: first),
                baseURL: first.baseURL,
                items: items
            )
        }
    }

    private var activeGroup: ProviderGroup? {
        if let selected = agent.providers.first(where: { $0.id == agent.selectedID }) {
            let key = groupKey(for: selected)
            return providerGroups.first(where: { $0.key == key })
        }
        return providerGroups.first
    }

    private func modelsForGroup(_ group: ProviderGroup) -> [String] {
        var seen = Set<String>()
        var models: [String] = []
        let primary = group.items.first(where: { $0.id == agent.selectedID }) ?? group.items.first
        for item in group.items {
            let m = item.model.trimmingCharacters(in: .whitespacesAndNewlines)
            if !m.isEmpty, seen.insert(m).inserted {
                models.append(m)
            }
            for liveModel in item.availableModels where !liveModel.isEmpty && seen.insert(liveModel).inserted {
                models.append(liveModel)
            }
        }
        if let primary {
            for catalogModel in agent.catalogModelIDs(for: primary) where !catalogModel.isEmpty && seen.insert(catalogModel).inserted {
                models.append(catalogModel)
            }
        }
        if let preset = primary.flatMap({ LocalPresets.matching(provider: $0) })
            ?? LocalPresets.all.first(where: { $0.baseURL.caseInsensitiveCompare(group.baseURL) == .orderedSame }) {
            for m in preset.models where seen.insert(m).inserted {
                models.append(m)
            }
        }
        return models
    }

    private func selectModel(_ modelName: String, in group: ProviderGroup) {
        if let existing = group.items.first(where: { $0.model == modelName }) {
            agent.select(existing.id)
            return
        }
        let target = group.items.first(where: { $0.id == agent.selectedID }) ?? group.items.first
        guard var updated = target else { return }
        updated.model = modelName
        if !updated.reasoningEffort.isEmpty,
           !agent.supportedReasoningEfforts(for: updated).contains(updated.reasoningEffort) {
            updated.reasoningEffort = ""
        }
        agent.save(updated)
        agent.select(updated.id)
    }

    private var sheetBackground: Color { Color(uiColor: .systemGroupedBackground) }
    private var cardBackground: Color { Color(uiColor: .secondarySystemGroupedBackground) }

    var body: some View {
        VStack(spacing: 16) {
            Text("本机配置")
                .font(.headline.weight(.semibold))
                .padding(.top, 18)

            ScrollView {
                VStack(spacing: 14) {
                    quickConfigCard
                    oauthQuickConnectCard
                    savedProvidersCard
                    mcpCard
                }
                .padding(.horizontal, 18)
                .padding(.bottom, 8)
            }

            doneButton
                .padding(.horizontal, 18)
                .padding(.bottom, 16)
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .background(sheetBackground.ignoresSafeArea())
        .onAppear {
            mcp = agent.mcpURL ?? ""
            mcpExpanded = !(agent.mcpURL ?? "").isEmpty || agent.mcpError != nil
        }
        .task {
            async let catalog: Void = agent.refreshModelCatalog()
            async let oauthModels: Void = agent.refreshActiveOAuthModels()
            _ = await (catalog, oauthModels)
        }
        .sheet(item: $editing) { item in
            ProviderEditor(agent: agent, item: item)
        }
    }

    private var quickConfigCard: some View {
        let active = agent.provider
        let hasModel = activeGroup != nil && !active.model.isEmpty
        let showsSpeed = hasModel && agent.supportsServiceTier(for: active)
        let hasCustomTuning = !active.reasoningEffort.isEmpty || (showsSpeed && !active.serviceTier.isEmpty)
        return VStack(spacing: 12) {
            VStack(spacing: 0) {
                providerPickerRow
                Divider().opacity(0.45).padding(.leading, 16)
                modelPickerRow
                if hasModel {
                    Divider().opacity(0.45).padding(.leading, 16)
                    effortPickerRow(for: active)
                }
                if showsSpeed {
                    Divider().opacity(0.45).padding(.leading, 16)
                    speedPickerRow(for: active)
                }
                Divider().opacity(0.45).padding(.leading, 16)
                HStack(spacing: 12) {
                    Text("自动允许工具")
                        .font(.body)
                    Spacer(minLength: 8)
                    Toggle("", isOn: Binding(
                        get: { agent.autoAllowTools },
                        set: { agent.autoAllowTools = $0 }
                    ))
                    .labelsHidden()
                }
                .padding(.horizontal, 16)
                .padding(.vertical, 12)
                if let onOpenBalance {
                    Divider().opacity(0.45).padding(.leading, 16)
                    Button {
                        onOpenBalance()
                    } label: {
                        HStack(spacing: 10) {
                            Image(systemName: "creditcard")
                                .foregroundStyle(Color.accentColor)
                            Text("查看余额与配额")
                                .font(.body)
                                .foregroundStyle(.primary)
                            Spacer()
                            Image(systemName: "chevron.right")
                                .font(.caption.weight(.semibold))
                                .foregroundStyle(.tertiary)
                        }
                        .padding(.horizontal, 16)
                        .padding(.vertical, 12)
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                }
            }
            .background(cardBackground, in: RoundedRectangle(cornerRadius: 20, style: .continuous))
            .overlay(
                RoundedRectangle(cornerRadius: 20, style: .continuous)
                    .strokeBorder(Color.primary.opacity(0.06), lineWidth: 0.75)
            )

            if hasCustomTuning {
                Button {
                    agent.resetActiveProviderTuning()
                } label: {
                    HStack {
                        Text("重置为默认设置")
                            .font(.body)
                            .foregroundStyle(Color.blue)
                        Spacer()
                    }
                    .padding(.horizontal, 16)
                    .padding(.vertical, 14)
                    .background(cardBackground, in: RoundedRectangle(cornerRadius: 18, style: .continuous))
                    .overlay(
                        RoundedRectangle(cornerRadius: 18, style: .continuous)
                            .strokeBorder(Color.primary.opacity(0.06), lineWidth: 0.75)
                    )
                }
                .buttonStyle(.plain)
            }
        }
    }

    private var providerPickerRow: some View {
        HStack(spacing: 12) {
            Text("运营商")
                .font(.body)
            Spacer(minLength: 8)
            if providerGroups.isEmpty {
                Button {
                    editing = LocalProvider()
                } label: {
                    Text("去添加")
                        .font(.body)
                        .foregroundStyle(Color.blue)
                }
                .buttonStyle(.plain)
            } else {
                Menu {
                    ForEach(providerGroups) { group in
                        Button {
                            if let first = group.items.first {
                                agent.select(first.id)
                            }
                        } label: {
                            if group.key == activeGroup?.key {
                                Label(group.displayName, systemImage: "checkmark")
                            } else {
                                Text(group.displayName)
                            }
                        }
                    }
                    Divider()
                    Button {
                        editing = LocalProvider()
                    } label: {
                        Label("添加新服务商…", systemImage: "plus")
                    }
                } label: {
                    menuValueLabel(activeGroup?.displayName ?? "请选择")
                }
            }
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 15)
    }

    private var modelPickerRow: some View {
        HStack(spacing: 12) {
            HStack(spacing: 6) {
                Text("模型")
                    .font(.body)
                if agent.catalogLoading || agent.oauthModelsRefreshing {
                    ProgressView().controlSize(.mini)
                }
            }
            Spacer(minLength: 8)
            if let group = activeGroup {
                let models = modelsForGroup(group)
                let activeProvider = group.items.first(where: { $0.id == agent.selectedID }) ?? group.items.first
                Menu {
                    ForEach(models, id: \.self) { modelID in
                        let label = agent.displayName(forModelID: modelID, provider: activeProvider)
                        Button {
                            selectModel(modelID, in: group)
                        } label: {
                            if modelID == agent.provider.model {
                                Label(label, systemImage: "checkmark")
                            } else {
                                Text(label)
                            }
                        }
                    }
                    Divider()
                    Button {
                        Task {
                            async let c: Void = agent.refreshModelCatalog(force: true)
                            async let o: Void = agent.refreshActiveOAuthModels()
                            _ = await (c, o)
                        }
                    } label: {
                        Label("刷新最新模型列表", systemImage: "arrow.clockwise")
                    }
                } label: {
                    menuValueLabel(
                        agent.provider.model.isEmpty
                            ? "请选择"
                            : agent.displayName(forModelID: agent.provider.model, provider: activeProvider)
                    )
                }
            } else {
                Text("请先添加运营商")
                    .font(.subheadline)
                    .foregroundStyle(.secondary)
            }
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 15)
    }

    private func effortPickerRow(for active: LocalProvider) -> some View {
        let efforts = agent.supportedReasoningEfforts(for: active)
        return HStack(spacing: 12) {
            Text("强度")
                .font(.body)
            Spacer(minLength: 8)
            Menu {
                Button {
                    agent.updateActiveReasoningEffort("")
                } label: {
                    if active.reasoningEffort.isEmpty {
                        Label("默认", systemImage: "checkmark")
                    } else {
                        Text("默认")
                    }
                }
                ForEach(efforts, id: \.self) { effort in
                    Button {
                        agent.updateActiveReasoningEffort(effort)
                    } label: {
                        let label = LocalAgent.reasoningEffortLabel(effort)
                        if active.reasoningEffort.caseInsensitiveCompare(effort) == .orderedSame {
                            Label(label, systemImage: "checkmark")
                        } else {
                            Text(label)
                        }
                    }
                }
            } label: {
                menuValueLabel(LocalAgent.reasoningEffortLabel(active.reasoningEffort))
            }
            .accessibilityIdentifier("localEffortChoice")
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 15)
    }

    private func speedPickerRow(for active: LocalProvider) -> some View {
        let tiers = agent.supportedServiceTiers(for: active)
        return HStack(spacing: 12) {
            Text("速度")
                .font(.body)
            Spacer(minLength: 8)
            Menu {
                ForEach(tiers, id: \.self) { tier in
                    Button {
                        agent.updateActiveServiceTier(tier)
                    } label: {
                        let label = LocalAgent.serviceTierLabel(tier)
                        let isSelected = tier.isEmpty
                            ? active.serviceTier.isEmpty
                            : active.serviceTier.caseInsensitiveCompare(tier) == .orderedSame
                        if isSelected {
                            Label(label, systemImage: "checkmark")
                        } else {
                            Text(label)
                        }
                    }
                }
            } label: {
                menuValueLabel(LocalAgent.serviceTierLabel(active.serviceTier))
            }
            .accessibilityIdentifier("localSpeedChoice")
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 15)
    }

    private func oauthIconName(for kind: LocalProvider.AuthKind?) -> String {
        switch kind {
        case .githubCopilotOAuth: return "chevron.left.forwardslash.chevron.right"
        case .openaiOAuth: return "sparkles"
        case .commandCodeOAuth: return "terminal.fill"
        case .apiKey, nil: return "person.badge.key.fill"
        }
    }

    private func oauthSubtitle(for kind: LocalProvider.AuthKind?) -> String {
        switch kind {
        case .githubCopilotOAuth, .openaiOAuth:
            return "浏览器输入验证码即可完成授权"
        case .commandCodeOAuth:
            return "浏览器登录 Command Code 后粘贴授权密钥"
        case .apiKey, nil:
            return "免填 API Key 账号登录"
        }
    }

    private var oauthQuickConnectCard: some View {
        VStack(alignment: .leading, spacing: 8) {
            Text("OAuth 账号登录（免填 API Key）")
                .font(.caption.weight(.semibold))
                .foregroundStyle(.secondary)
                .padding(.horizontal, 6)

            VStack(spacing: 0) {
                ForEach(Array(LocalPresets.oauthPresets.enumerated()), id: \.element.id) { index, preset in
                    let existing = agent.providers.first {
                        $0.authKind == preset.oauthKind && !$0.apiKey.isEmpty
                    }
                    HStack(spacing: 12) {
                        ZStack {
                            RoundedRectangle(cornerRadius: 9, style: .continuous)
                                .fill(Color.blue.opacity(0.12))
                                .frame(width: 34, height: 34)
                            Image(systemName: oauthIconName(for: preset.oauthKind))
                                .font(.system(size: 14, weight: .semibold))
                                .foregroundStyle(Color.blue)
                        }
                        VStack(alignment: .leading, spacing: 2) {
                            Text(preset.name.replacingOccurrences(of: "（OAuth）", with: ""))
                                .font(.subheadline.weight(.medium))
                                .foregroundStyle(.primary)
                            if let existing {
                                let shownModel = existing.model.isEmpty
                                    ? preset.defaultModel
                                    : agent.displayName(forModelID: existing.model, provider: existing)
                                Text(shownModel.isEmpty ? "已授权" : "已授权 · \(shownModel)")
                                    .font(.caption)
                                    .foregroundStyle(.secondary)
                                    .lineLimit(1)
                            } else {
                                Text(oauthSubtitle(for: preset.oauthKind))
                                    .font(.caption)
                                    .foregroundStyle(.secondary)
                                    .lineLimit(1)
                            }
                        }
                        Spacer(minLength: 4)
                        Button {
                            UIImpactFeedbackGenerator(style: .light).impactOccurred()
                            if let existing {
                                editing = existing
                            } else {
                                editing = LocalProvider(
                                    name: preset.name,
                                    baseURL: preset.baseURL,
                                    model: preset.defaultModel,
                                    authKind: preset.oauthKind ?? .apiKey,
                                    availableModels: preset.models
                                )
                            }
                        } label: {
                            Text(existing != nil ? "管理" : "OAuth 登录")
                                .font(.caption.weight(.semibold))
                                .foregroundStyle(existing != nil ? Color.green : .white)
                                .padding(.horizontal, 12)
                                .padding(.vertical, 6)
                                .background(
                                    existing != nil ? Color.green.opacity(0.12) : Color.blue,
                                    in: Capsule()
                                )
                        }
                        .buttonStyle(.plain)
                    }
                    .padding(.horizontal, 16)
                    .padding(.vertical, 12)

                    if index < LocalPresets.oauthPresets.count - 1 {
                        Divider().opacity(0.45).padding(.leading, 62)
                    }
                }
            }
            .background(cardBackground, in: RoundedRectangle(cornerRadius: 20, style: .continuous))
            .overlay(
                RoundedRectangle(cornerRadius: 20, style: .continuous)
                    .strokeBorder(Color.primary.opacity(0.06), lineWidth: 0.75)
            )
        }
    }

    private var savedProvidersCard: some View {
        VStack(alignment: .leading, spacing: 8) {
            Text("已配置的服务商与密钥")
                .font(.caption.weight(.semibold))
                .foregroundStyle(.secondary)
                .padding(.horizontal, 6)

            VStack(spacing: 0) {
                if agent.providers.isEmpty {
                    Text("还没有配置任何本机服务商，点下方添加即可直接使用。")
                        .font(.footnote)
                        .foregroundStyle(.secondary)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .padding(.horizontal, 16)
                        .padding(.vertical, 14)
                } else {
                    ForEach(Array(agent.providers.enumerated()), id: \.element.id) { index, item in
                        let isSelected = agent.selectedID == item.id
                        HStack(spacing: 10) {
                            Button {
                                UIImpactFeedbackGenerator(style: .light).impactOccurred()
                                agent.select(item.id)
                            } label: {
                                HStack(spacing: 10) {
                                    Image(systemName: isSelected ? "checkmark.circle.fill" : "circle")
                                        .font(.system(size: 18))
                                        .foregroundStyle(isSelected ? Color.blue : Color.secondary.opacity(0.4))
                                    VStack(alignment: .leading, spacing: 2) {
                                        HStack(spacing: 6) {
                                            Text(displayName(for: item).replacingOccurrences(of: "（OAuth）", with: ""))
                                                .font(.subheadline.weight(.medium))
                                                .foregroundStyle(.primary)
                                            if item.isOAuth {
                                                Text("OAuth")
                                                    .font(.caption2.weight(.semibold))
                                                    .foregroundStyle(Color.blue)
                                                    .padding(.horizontal, 6)
                                                    .padding(.vertical, 2)
                                                    .background(Color.blue.opacity(0.12), in: Capsule())
                                            }
                                        }
                                        Text(item.model.isEmpty
                                             ? "未选择模型"
                                             : agent.displayName(forModelID: item.model, provider: item))
                                            .font(.caption)
                                            .foregroundStyle(.secondary)
                                            .lineLimit(1)
                                    }
                                    Spacer(minLength: 4)
                                }
                                .contentShape(Rectangle())
                            }
                            .buttonStyle(.plain)

                            Button {
                                editing = item
                            } label: {
                                Text("编辑")
                                    .font(.caption.weight(.medium))
                                    .foregroundStyle(Color.blue)
                                    .padding(.horizontal, 10)
                                    .padding(.vertical, 5)
                                    .background(Color.blue.opacity(0.10), in: Capsule())
                            }
                            .buttonStyle(.plain)
                        }
                        .padding(.horizontal, 16)
                        .padding(.vertical, 12)

                        if index < agent.providers.count - 1 {
                            Divider().opacity(0.45).padding(.leading, 44)
                        }
                    }
                }

                Divider().opacity(0.45)

                Button {
                    editing = LocalProvider()
                } label: {
                    HStack(spacing: 8) {
                        Image(systemName: "plus.circle.fill")
                            .font(.body)
                        Text("添加服务商")
                            .font(.body.weight(.medium))
                        Spacer()
                    }
                    .foregroundStyle(Color.blue)
                    .padding(.horizontal, 16)
                    .padding(.vertical, 14)
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
            }
            .background(cardBackground, in: RoundedRectangle(cornerRadius: 20, style: .continuous))
            .overlay(
                RoundedRectangle(cornerRadius: 20, style: .continuous)
                    .strokeBorder(Color.primary.opacity(0.06), lineWidth: 0.75)
            )

            Text("点选可直接切换当前模型，点右侧「编辑」可修改密钥或删除。所有密钥仅保存在本机。")
                .font(.caption2)
                .foregroundStyle(.secondary)
                .padding(.horizontal, 6)
        }
    }

    private var mcpCard: some View {
        VStack(alignment: .leading, spacing: 0) {
            DisclosureGroup(isExpanded: $mcpExpanded) {
                VStack(alignment: .leading, spacing: 10) {
                    TextField("MCP 服务地址（可选，HTTP）", text: $mcp)
                        .textInputAutocapitalization(.never)
                        .autocorrectionDisabled()
                        .keyboardType(.URL)
                        .padding(.horizontal, 12)
                        .padding(.vertical, 10)
                        .background(Color.primary.opacity(0.05), in: RoundedRectangle(cornerRadius: 10, style: .continuous))
                        .accessibilityIdentifier("mcpURL")

                    HStack {
                        Button("保存并连接") {
                            Task { await agent.setMCP(mcp) }
                        }
                        .buttonStyle(.borderedProminent)
                        .controlSize(.small)
                        .disabled(mcp == (agent.mcpURL ?? ""))

                        Spacer()
                        if let error = agent.mcpError {
                            Text(error)
                                .font(.caption2)
                                .foregroundStyle(.red)
                                .lineLimit(2)
                        } else if !agent.mcpURL.isNilOrEmpty {
                            Label("已连接", systemImage: "checkmark.circle.fill")
                                .font(.caption)
                                .foregroundStyle(.green)
                        }
                    }

                    Text("仅支持 HTTP 协议的 MCP 服务器地址（iOS 不支持 stdio）。")
                        .font(.caption2)
                        .foregroundStyle(.secondary)
                }
                .padding(.top, 12)
            } label: {
                HStack(spacing: 8) {
                    Text("MCP 工具（可选）")
                        .font(.body)
                        .foregroundStyle(.primary)
                    if !agent.mcpURL.isNilOrEmpty {
                        Circle()
                            .fill(Color.green)
                            .frame(width: 7, height: 7)
                    }
                }
            }
            .padding(.horizontal, 16)
            .padding(.vertical, 14)
        }
        .background(cardBackground, in: RoundedRectangle(cornerRadius: 18, style: .continuous))
        .overlay(
            RoundedRectangle(cornerRadius: 18, style: .continuous)
                .strokeBorder(Color.primary.opacity(0.06), lineWidth: 0.75)
        )
    }

    private var doneButton: some View {
        Button {
            dismiss()
        } label: {
            Text("完成")
                .font(.body.weight(.semibold))
                .foregroundStyle(.white)
                .frame(maxWidth: .infinity)
                .frame(height: 52)
                .background(Color.blue, in: Capsule())
        }
        .buttonStyle(.plain)
    }

    private func menuValueLabel(_ text: String) -> some View {
        HStack(spacing: 5) {
            Text(text)
                .font(.body)
                .foregroundStyle(.secondary)
                .lineLimit(1)
                .truncationMode(.tail)
            Image(systemName: "chevron.up.chevron.down")
                .font(.caption.weight(.semibold))
                .foregroundStyle(.secondary)
        }
    }
}

/// Tool traffic is context, not content: one collapsed line unless asked.
private struct ViewedImage: Identifiable {
    let encoded: String
    var id: String { String(encoded.prefix(64)) }
}

private struct ToolRow: View {
    let message: LocalMessage
    @State private var expanded = false

    private var summary: String {
        message.text.split(separator: "\n").first.map(String.init) ?? message.text
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            Button { withAnimation(.easeInOut(duration: 0.15)) { expanded.toggle() } } label: {
                HStack(spacing: 6) {
                    Image(systemName: "hammer").font(.caption2)
                    Text(message.toolName ?? "tool").font(.caption)
                    Text(summary).font(.caption).foregroundStyle(.secondary)
                        .lineLimit(1).truncationMode(.middle)
                    Spacer(minLength: 0)
                    Image(systemName: expanded ? "chevron.up" : "chevron.down").font(.caption2)
                }
                .foregroundStyle(.secondary)
            }
            .buttonStyle(.plain)
            if expanded {
                Text(message.text)
                    .font(.system(.caption, design: .monospaced))
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .textSelection(.enabled)
            }
        }
        .padding(8)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(Color.secondary.opacity(0.08), in: RoundedRectangle(cornerRadius: 8))
    }
}

/// Speech-bubble silhouette with a soft bottom tail: trailing for outgoing
/// messages, mirrored to the leading side for incoming replies.
/// Isolated live-streaming rows for `LocalView`. Because only this child view
/// observes `agent.streamingText`, streaming tokens never invalidate the parent
/// `List` or re-evaluate earlier messages in long conversations. Settled chunks
/// and the growing tail render as separate bounded `List` cells so even a long
/// novel chapter never creates a tall `CALayer` while streaming.
@MainActor
private struct LocalStreamingRows: View {
    let agent: LocalAgent
    let busyLabel: String
    let onOpenFile: (String) -> Void
    let onGrow: () -> Void

    var body: some View {
        let isStreamingThisSession = agent.streamingSessionID != nil
            && agent.streamingSessionID == agent.currentID
            && !agent.streamingText.isEmpty
        if isStreamingThisSession {
            let split = LocalMarkdown.splitForStreaming(agent.streamingText)
            let tailChunks = split.liveTail.isEmpty
                ? []
                : LocalMarkdown.splitMarkdownChunks(LocalMarkdown.sanitizeSingleTildes(split.liveTail))
            let totalCount = split.settledChunks.count + tailChunks.count
            let isShortSingle = totalCount == 1 && agent.streamingText.count <= 600
            ForEach(Array(split.settledChunks.enumerated()), id: \.offset) { idx, chunk in
                let position = BubbleSegmentPosition.position(at: idx, count: totalCount)
                HStack(alignment: .top, spacing: 0) {
                    MarkdownChunkView(text: chunk)
                        .equatable()
                        .environment(\.openURL, OpenURLAction { url in
                            guard url.scheme?.lowercased() == "file" else {
                                return .systemAction
                            }
                            onOpenFile(url.path)
                            return .handled
                        })
                        .modifier(
                            AssistantBubbleSegmentBackground(
                                position: position,
                                isShortSingle: isShortSingle
                            )
                        )
                    Spacer(minLength: 40)
                }
                .id("local-stream-c-\(idx)")
                .listRowSeparator(.hidden)
                .listRowBackground(Color.clear)
                .listRowInsets(Self.insets(for: position))
                .onChange(of: agent.streamingText.count) { _, _ in
                    if tailChunks.isEmpty && idx == split.settledChunks.count - 1 {
                        onGrow()
                    }
                }
            }
            ForEach(Array(tailChunks.enumerated()), id: \.offset) { idx, chunk in
                let globalIndex = split.settledChunks.count + idx
                let position = BubbleSegmentPosition.position(at: globalIndex, count: totalCount)
                HStack(alignment: .top, spacing: 0) {
                    MarkdownChunkView(text: chunk)
                        .equatable()
                        .environment(\.openURL, OpenURLAction { url in
                            guard url.scheme?.lowercased() == "file" else {
                                return .systemAction
                            }
                            onOpenFile(url.path)
                            return .handled
                        })
                        .modifier(
                            AssistantBubbleSegmentBackground(
                                position: position,
                                isShortSingle: isShortSingle
                            )
                        )
                    Spacer(minLength: 40)
                }
                .id("local-stream-t-\(idx)")
                .listRowSeparator(.hidden)
                .listRowBackground(Color.clear)
                .listRowInsets(Self.insets(for: position))
                .transaction { $0.animation = nil }
                .onChange(of: agent.streamingText.count) { _, _ in
                    if idx == tailChunks.count - 1 {
                        onGrow()
                    }
                }
            }
            if let status = agent.transientStatus, !status.isEmpty {
                HStack(spacing: 6) {
                    ProgressView()
                        .controlSize(.mini)
                    Text(status)
                        .font(.caption)
                        .foregroundStyle(.secondary)
                }
                .padding(.horizontal, 10)
                .padding(.vertical, 5)
                .background(.ultraThinMaterial, in: Capsule())
                .id("local-stream-status")
                .listRowSeparator(.hidden)
                .listRowBackground(Color.clear)
                .listRowInsets(EdgeInsets(top: 4, leading: 20, bottom: 4, trailing: 16))
            }
        } else if agent.busy {
            HStack(alignment: .top, spacing: 0) {
                HStack(alignment: .center, spacing: 8) {
                    TypingDotsView()
                    Text(busyLabel)
                        .font(.footnote)
                        .foregroundStyle(.secondary)
                        .lineLimit(2)
                }
                .padding(.leading, 18)
                .padding(.trailing, 14)
                .padding(.vertical, 11)
                .background(Color.secondary.opacity(0.10), in: ChatBubbleShape(isFromCurrentUser: false))
                Spacer(minLength: 40)
            }
            .id("local-stream-busy")
            .listRowSeparator(.hidden)
            .listRowBackground(Color.clear)
            .listRowInsets(EdgeInsets(top: 7, leading: 16, bottom: 7, trailing: 16))
        }
    }

    private static func insets(for position: BubbleSegmentPosition) -> EdgeInsets {
        switch position {
        case .single:
            return EdgeInsets(top: 7, leading: 16, bottom: 7, trailing: 16)
        case .top:
            return EdgeInsets(top: 7, leading: 16, bottom: 0, trailing: 16)
        case .middle:
            return EdgeInsets(top: 0, leading: 16, bottom: 0, trailing: 16)
        case .bottom:
            return EdgeInsets(top: 0, leading: 16, bottom: 7, trailing: 16)
        }
    }
}

/// Uses CoreAnimation's native `RoundedRectangle` for long assistant replies (> 600 chars)
/// and avoids full-height `Shape.stroke` overlays so tall bubbles never exceed iOS's
/// Metal texture backing-store limits.
struct AssistantBubbleBackground: ViewModifier {
    let isLong: Bool

    func body(content: Content) -> some View {
        if isLong {
            content
                .padding(.horizontal, 14)
                .padding(.vertical, 12)
                .background(
                    Color.secondary.opacity(0.10),
                    in: RoundedRectangle(cornerRadius: 18, style: .continuous)
                )
        } else {
            content
                .padding(.leading, 18)
                .padding(.trailing, 12)
                .padding(.vertical, 12)
                .background(
                    Color.secondary.opacity(0.10),
                    in: ChatBubbleShape(isFromCurrentUser: false)
                )
        }
    }
}

struct UserBubbleBackground: ViewModifier {
    let isLong: Bool
    var verticalPadding: CGFloat = 12

    func body(content: Content) -> some View {
        if isLong {
            content
                .padding(.horizontal, 14)
                .padding(.vertical, verticalPadding)
                .background(Color.blue, in: RoundedRectangle(cornerRadius: 18, style: .continuous))
        } else {
            content
                .padding(.leading, 12)
                .padding(.trailing, 18)
                .padding(.vertical, verticalPadding)
                .background(Color.blue, in: ChatBubbleShape(isFromCurrentUser: true))
        }
    }
}

struct ChatBubbleShape: Shape {
    let isFromCurrentUser: Bool
    var cornerRadius: CGFloat = 18
    var tailWidth: CGFloat = 6

    func path(in rect: CGRect) -> Path {
        guard rect.width > 0, rect.height > 0 else { return Path() }
        let w = rect.width
        let h = rect.height
        let t = min(tailWidth, w * 0.2)
        let right = w - t
        let r = min(cornerRadius, right / 2, h / 2)
        let k = r * 0.55228475
        let tailHeight = min(16, max(4, h - r))
        let endX = max(r, right - r)
        let notchX = max(endX + 1.5, right - 4.5)
        let notchY = min(h - 1, h - 3.6)

        var path = Path()
        path.move(to: CGPoint(x: r, y: 0))
        path.addLine(to: CGPoint(x: right - r, y: 0))
        // Top-right corner
        path.addCurve(
            to: CGPoint(x: right, y: r),
            control1: CGPoint(x: right - r + k, y: 0),
            control2: CGPoint(x: right, y: r - k)
        )
        // Right edge into outer tail curve
        path.addLine(to: CGPoint(x: right, y: h - tailHeight))
        path.addCurve(
            to: CGPoint(x: w, y: h),
            control1: CGPoint(x: right, y: h - tailHeight * 0.35),
            control2: CGPoint(x: right + t * 0.35, y: h - 1.2)
        )
        // Concave scoop from tail tip back to bottom edge
        path.addCurve(
            to: CGPoint(x: notchX, y: notchY),
            control1: CGPoint(x: right + t * 0.18, y: h + 0.6),
            control2: CGPoint(x: right - 1.5, y: h - 0.5)
        )
        path.addCurve(
            to: CGPoint(x: endX, y: h),
            control1: CGPoint(x: notchX - 3.2, y: h - 0.8),
            control2: CGPoint(x: endX + 4, y: h)
        )
        // Bottom edge and remaining corners
        path.addLine(to: CGPoint(x: r, y: h))
        path.addCurve(
            to: CGPoint(x: 0, y: h - r),
            control1: CGPoint(x: r - k, y: h),
            control2: CGPoint(x: 0, y: h - r + k)
        )
        path.addLine(to: CGPoint(x: 0, y: r))
        path.addCurve(
            to: CGPoint(x: r, y: 0),
            control1: CGPoint(x: 0, y: r - k),
            control2: CGPoint(x: r - k, y: 0)
        )
        path.closeSubpath()

        let transform = isFromCurrentUser
            ? CGAffineTransform(translationX: rect.minX, y: rect.minY)
            : CGAffineTransform(translationX: rect.maxX, y: rect.minY).scaledBy(x: -1, y: 1)
        return path.applying(transform)
    }
}

private struct RemoteCloseTarget: Identifiable {
    let hostID: UUID
    let summary: SessionSummary
    let closeOnly: Bool
    var id: String { "\(hostID.uuidString):\(summary.id):\(closeOnly)" }
    var isTerminal: Bool { summary.projectID == "mtty" }
}

private struct SessionDrawer: View {
    @Bindable var agent: LocalAgent
    @Bindable var remote: AppModel
    @Binding var remoteEnabled: Bool
    @Binding var activeRemote: RemoteSelection?
    var close: () -> Void
    var onAccount: () -> Void
    var onSettings: () -> Void
    var onProviders: () -> Void
    var onAppearance: () -> Void
    var onGuide: () -> Void
    var onCreateRemoteSession: (UUID) -> Void
    var onSyncRemote: () -> Void
    @State private var renaming: LocalSession?
    @State private var title = ""
    @State private var creatingGroup = false
    @State private var newGroupName = ""
    @State private var pendingMoveSessionID: UUID?
    @State private var renamingGroup: LocalSessionGroup?
    @State private var groupNameDraft = ""
    @State private var closingRemoteTarget: RemoteCloseTarget?
    @State private var closingRemoteError: String?
    @State private var revokingOfflineHost: HubDirectoryHost?
    @State private var revokingHostBusy = false
    @AppStorage("miao.sidebar.collapsedGroups") private var collapsedGroupsRaw = ""
    @AppStorage("miao.sidebar.collapsedHosts") private var collapsedHostsRaw = ""
    @AppStorage("miao.localSessionSortOrder") private var sessionSortOrderRaw = LocalSessionSortOrder.lastInput.rawValue
    @State private var query = ""
    @State private var searching = false

    private static func decodeIDSet(_ raw: String) -> Set<String> {
        guard !raw.isEmpty,
              let data = raw.data(using: .utf8),
              let list = try? JSONDecoder().decode([String].self, from: data) else {
            return []
        }
        return Set(list)
    }

    private static func encodeIDSet(_ set: Set<String>) -> String {
        guard !set.isEmpty,
              let data = try? JSONEncoder().encode(Array(set).sorted()),
              let text = String(data: data, encoding: .utf8) else {
            return ""
        }
        return text
    }

    private var collapsedGroups: Set<String> { Self.decodeIDSet(collapsedGroupsRaw) }
    private var collapsedHosts: Set<String> { Self.decodeIDSet(collapsedHostsRaw) }

    private func isGroupCollapsed(_ id: UUID) -> Bool {
        collapsedGroups.contains(id.uuidString)
    }

    private func toggleGroupCollapsed(_ id: UUID) {
        var next = collapsedGroups
        let key = id.uuidString
        if next.contains(key) { next.remove(key) } else { next.insert(key) }
        collapsedGroupsRaw = Self.encodeIDSet(next)
    }

    private func expandGroup(_ id: UUID) {
        var next = collapsedGroups
        guard next.remove(id.uuidString) != nil else { return }
        collapsedGroupsRaw = Self.encodeIDSet(next)
    }

    private func hostCollapseKey(_ record: AuthorizedHost) -> String {
        record.host.target.hostID
    }

    private func isHostCollapsed(_ record: AuthorizedHost) -> Bool {
        collapsedHosts.contains(hostCollapseKey(record))
    }

    private func toggleHostCollapsed(_ record: AuthorizedHost) {
        var next = collapsedHosts
        let key = hostCollapseKey(record)
        if next.contains(key) { next.remove(key) } else { next.insert(key) }
        collapsedHostsRaw = Self.encodeIDSet(next)
    }

    private func expandHost(_ record: AuthorizedHost) {
        var next = collapsedHosts
        guard next.remove(hostCollapseKey(record)) != nil else { return }
        collapsedHostsRaw = Self.encodeIDSet(next)
    }

    private var trimmedQuery: String {
        query.trimmingCharacters(in: .whitespacesAndNewlines)
    }

    private var sortOrder: LocalSessionSortOrder {
        LocalSessionSortOrder(rawValue: sessionSortOrderRaw) ?? .lastInput
    }

    private func sortedLocalSessions(_ list: [LocalSession]) -> [LocalSession] {
        switch sortOrder {
        case .lastInput:
            return list.sorted { lhs, rhs in
                if lhs.effectiveLastInput != rhs.effectiveLastInput {
                    return lhs.effectiveLastInput > rhs.effectiveLastInput
                }
                return lhs.updated > rhs.updated
            }
        case .created:
            // Preserve array order (newest created first) when legacy entries lack `created`.
            let indexed = Array(list.enumerated())
            return indexed.sorted { lhs, rhs in
                if let lc = lhs.element.created, let rc = rhs.element.created, lc != rc {
                    return lc > rc
                }
                return lhs.offset < rhs.offset
            }.map(\.element)
        case .title:
            return list.sorted { lhs, rhs in
                let lt = lhs.title.isEmpty ? "新会话" : lhs.title
                let rt = rhs.title.isEmpty ? "新会话" : rhs.title
                let cmp = lt.localizedStandardCompare(rt)
                if cmp != .orderedSame { return cmp == .orderedAscending }
                return lhs.effectiveLastInput > rhs.effectiveLastInput
            }
        }
    }

    private var shown: [LocalSession] {
        let base = sortedLocalSessions(agent.activeSessions)
        guard !trimmedQuery.isEmpty else { return base }
        let groupNames = Dictionary(uniqueKeysWithValues: agent.groups.map { ($0.id, $0.name) })
        return base.filter { session in
            session.title.localizedCaseInsensitiveContains(trimmedQuery)
                || session.messages.contains { $0.text.localizedCaseInsensitiveContains(trimmedQuery) }
                || (session.groupID.flatMap { groupNames[$0] }?.localizedCaseInsensitiveContains(trimmedQuery) ?? false)
        }
    }

    private func sessions(in groupID: UUID?) -> [LocalSession] {
        shown.filter { $0.groupID == groupID }
    }

    private func remoteSessions(for client: HostClient) -> [SessionSummary] {
        var seen = Set<String>()
        var all: [SessionSummary] = []
        for list in client.lists.values {
            for item in list where !item.archived && seen.insert(item.id).inserted {
                all.append(item)
            }
        }
        all.sort { lhs, rhs in
            if lhs.pinned != rhs.pinned { return lhs.pinned }
            switch sortOrder {
            case .lastInput:
                let lDate = lhs.updated ?? lhs.created ?? .distantPast
                let rDate = rhs.updated ?? rhs.created ?? .distantPast
                return lDate > rDate
            case .created:
                let lDate = lhs.created ?? lhs.updated ?? .distantPast
                let rDate = rhs.created ?? rhs.updated ?? .distantPast
                return lDate > rDate
            case .title:
                let cmp = lhs.title.localizedStandardCompare(rhs.title)
                if cmp != .orderedSame { return cmp == .orderedAscending }
                let lDate = lhs.updated ?? lhs.created ?? .distantPast
                let rDate = rhs.updated ?? rhs.created ?? .distantPast
                return lDate > rDate
            }
        }
        guard !trimmedQuery.isEmpty else { return all }
        return all.filter { $0.title.localizedCaseInsensitiveContains(trimmedQuery) }
    }

    private var pendingDiscoveredHosts: [HubDirectoryHost] {
        let connectedIDs = Set(remote.hosts.map(\.host.target.hostID))
        return remote.discoveredHosts.filter { $0.revokedAt == nil && $0.online && !connectedIDs.contains($0.hostID) }
    }

    private var offlineDiscoveredHosts: [HubDirectoryHost] {
        let connectedIDs = Set(remote.hosts.map(\.host.target.hostID))
        return remote.discoveredHosts.filter { $0.revokedAt == nil && !$0.online && !connectedIDs.contains($0.hostID) }
    }

    private var remoteToggleBinding: Binding<Bool> {
        Binding(
            get: { remoteEnabled },
            set: { next in
                if next {
                    remoteEnabled = true
                    if remote.accountSignedIn {
                        onSyncRemote()
                    } else {
                        Task {
                            remote.accountURL = ""
                            await remote.signInWithOAuth(provider: "github")
                            if remote.accountSignedIn {
                                onSyncRemote()
                            } else {
                                remoteEnabled = false
                            }
                        }
                    }
                } else {
                    remoteEnabled = false
                    activeRemote = nil
                }
            }
        )
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack(alignment: .center, spacing: 8) {
                HStack(alignment: .center, spacing: 8) {
                    MiaoCatMarkView(size: 38)
                    Text("miao")
                        .font(.system(size: 30, weight: .bold))
                }
                Spacer()
                Button {
                    pendingMoveSessionID = nil
                    newGroupName = ""
                    creatingGroup = true
                } label: {
                    Image(systemName: "folder.badge.plus")
                        .font(.system(size: 16, weight: .semibold))
                        .frame(width: 40, height: 40)
                        .background(Color.primary.opacity(0.08), in: Circle())
                }
                .buttonStyle(.plain)
                .accessibilityIdentifier("localNewGroup")
                .accessibilityLabel("新建分组")

                Button {
                    withAnimation(.snappy(duration: 0.2)) { searching.toggle() }
                } label: {
                    Image(systemName: "magnifyingglass")
                        .font(.system(size: 17, weight: .semibold))
                        .frame(width: 40, height: 40)
                        .background(Color.primary.opacity(0.08), in: Circle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel("搜索会话")
            }
            .padding(.horizontal, 20)
            .padding(.top, 10)
            .padding(.bottom, 14)

            if searching {
                HStack(spacing: 6) {
                    Image(systemName: "magnifyingglass")
                        .font(.footnote)
                        .foregroundStyle(.secondary)
                    TextField("搜索会话或分组", text: $query)
                        .textFieldStyle(.plain)
                        .autocorrectionDisabled()
                        .textInputAutocapitalization(.never)
                    if !query.isEmpty {
                        Button { query = "" } label: {
                            Image(systemName: "xmark.circle.fill")
                                .foregroundStyle(.secondary)
                        }
                        .buttonStyle(.plain)
                    }
                }
                .padding(.horizontal, 10)
                .padding(.vertical, 8)
                .background(Color.primary.opacity(0.06), in: RoundedRectangle(cornerRadius: 10, style: .continuous))
                .padding(.horizontal, 20)
                .padding(.bottom, 12)
            }

            VStack(spacing: 0) {
                Button {
                    close()
                    onAccount()
                } label: {
                    HStack(spacing: 8) {
                        Label("账号", systemImage: "person.crop.circle")
                            .font(.system(size: 16))
                        Spacer(minLength: 4)
                        if remote.accountSignedIn {
                            Text(remote.accountProfile?.displayName ?? "已登录")
                                .font(.caption)
                                .foregroundStyle(.secondary)
                                .lineLimit(1)
                                .truncationMode(.middle)
                        } else {
                            Text("未登录")
                                .font(.caption)
                                .foregroundStyle(.secondary)
                        }
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(.horizontal, 12)
                    .padding(.vertical, 11)
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityIdentifier("localAccountMenu")
                drawerRow("服务商与模型", "key.horizontal") {
                    close()
                    onProviders()
                }
                drawerRow("外观", "paintbrush") {
                    close()
                    onAppearance()
                }
                drawerRow("设置", "gearshape") {
                    close()
                    onSettings()
                }
                drawerRow("使用手册", "book.closed") {
                    close()
                    onGuide()
                }
            }
            .padding(.horizontal, 8)

            Divider()
                .padding(.horizontal, 20)
                .padding(.vertical, 10)

            ScrollView {
                LazyVStack(alignment: .leading, spacing: 2) {
                    if remoteEnabled && remote.accountSignedIn {
                        remoteComputersSection
                    }

                    if agent.groups.isEmpty {
                        if remoteEnabled && remote.accountSignedIn && !shown.isEmpty {
                            Text("本机")
                                .font(.caption.weight(.semibold))
                                .foregroundStyle(.secondary)
                                .padding(.horizontal, 12)
                                .padding(.top, 10)
                                .padding(.bottom, 4)
                        }
                        ForEach(shown) { item in
                            sessionRow(item)
                        }
                    } else {
                        ForEach(agent.groups) { group in
                            let items = sessions(in: group.id)
                            let isExpanded = !isGroupCollapsed(group.id) || !trimmedQuery.isEmpty
                            if trimmedQuery.isEmpty || !items.isEmpty || group.name.localizedCaseInsensitiveContains(trimmedQuery) {
                                groupHeader(group, count: items.count, isExpanded: isExpanded)
                                if isExpanded {
                                    if items.isEmpty {
                                        Text("暂无会话")
                                            .font(.caption)
                                            .foregroundStyle(.secondary)
                                            .padding(.leading, 32)
                                            .padding(.vertical, 6)
                                    } else {
                                        ForEach(items) { item in
                                            sessionRow(item, indented: true)
                                        }
                                    }
                                }
                            }
                        }

                        let ungrouped = sessions(in: nil)
                        if !ungrouped.isEmpty {
                            Text("未分组")
                                .font(.caption.weight(.semibold))
                                .foregroundStyle(.secondary)
                                .padding(.horizontal, 12)
                                .padding(.top, 12)
                                .padding(.bottom, 4)
                            ForEach(ungrouped) { item in
                                sessionRow(item)
                            }
                        }
                    }
                }
                .padding(.horizontal, 8)
                .padding(.bottom, 16)
            }

            Divider()
                .padding(.horizontal, 16)

            VStack(alignment: .leading, spacing: 10) {
                HStack(spacing: 10) {
                    Button {
                        close()
                        onAccount()
                    } label: {
                        HStack(spacing: 10) {
                            Image(systemName: "desktopcomputer")
                                .font(.system(size: 16, weight: .medium))
                                .foregroundStyle(remoteEnabled && remote.accountSignedIn ? Color.blue : .secondary)
                                .frame(width: 22)
                            VStack(alignment: .leading, spacing: 2) {
                                HStack(spacing: 4) {
                                    Text("远程控制")
                                        .font(.subheadline.weight(.semibold))
                                    Image(systemName: "chevron.right")
                                        .font(.caption2.weight(.semibold))
                                        .foregroundStyle(.tertiary)
                                }
                                if remote.accountBusy {
                                    HStack(spacing: 6) {
                                        ProgressView().controlSize(.mini)
                                        Text("正在登录 GitHub…")
                                            .font(.caption2)
                                            .foregroundStyle(.secondary)
                                    }
                                } else if let error = remote.accountError {
                                    Text(error)
                                        .font(.caption2)
                                        .foregroundStyle(.red)
                                        .lineLimit(2)
                                } else if remoteEnabled && remote.accountSignedIn {
                                    Text(remote.accountProfile.map { "已登录 · \($0.displayName)" } ?? "已通过 GitHub 连接")
                                        .font(.caption2)
                                        .foregroundStyle(.secondary)
                                        .lineLimit(1)
                                        .truncationMode(.middle)
                                } else if remote.accountSignedIn {
                                    Text(remote.accountProfile.map { "账号：\($0.displayName)" } ?? "已登录 GitHub，点右侧开启")
                                        .font(.caption2)
                                        .foregroundStyle(.secondary)
                                        .lineLimit(1)
                                        .truncationMode(.middle)
                                } else {
                                    Text("用 GitHub 登录连接电脑")
                                        .font(.caption2)
                                        .foregroundStyle(.secondary)
                                }
                            }
                            Spacer(minLength: 4)
                        }
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .accessibilityIdentifier("remoteControlAccountButton")

                    Toggle("", isOn: remoteToggleBinding)
                        .labelsHidden()
                        .disabled(remote.accountBusy)
                        .accessibilityIdentifier("remoteControlToggle")
                        .accessibilityLabel("远程控制")
                }
                .contentShape(Rectangle())
                .contextMenu {
                    if remote.accountSignedIn {
                        Button {
                            close()
                            onAccount()
                        } label: {
                            Label("账号与电脑管理", systemImage: "person.crop.circle")
                        }
                        Button { onSyncRemote() } label: {
                            Label("刷新电脑列表", systemImage: "arrow.clockwise")
                        }
                        Button(role: .destructive) {
                            remoteEnabled = false
                            activeRemote = nil
                            Task { await remote.signOut() }
                        } label: {
                            Label("退出 GitHub 账号", systemImage: "rectangle.portrait.and.arrow.right")
                        }
                    }
                }

                Button {
                    activeRemote = nil
                    agent.newSession()
                    close()
                } label: {
                    Label("新会话", systemImage: "square.and.pencil")
                        .font(.system(size: 15, weight: .semibold))
                        .foregroundStyle(.white)
                        .padding(.horizontal, 16)
                        .padding(.vertical, 11)
                        .background(Color.blue, in: Capsule())
                }
                .buttonStyle(.plain)
                .accessibilityIdentifier("localNewSession")
            }
            .padding(.horizontal, 18)
            .padding(.vertical, 12)
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        .background(drawerSurface, ignoresSafeAreaEdges: [.top, .bottom, .leading])
        .alert("重命名会话", isPresented: Binding(get: { renaming != nil }, set: { if !$0 { renaming = nil } })) {
            TextField("名称", text: $title)
            Button("保存") {
                if let item = renaming { agent.renameSession(item.id, title: title) }
                renaming = nil
            }
            Button("取消", role: .cancel) { renaming = nil }
        }
        .alert("新建分组", isPresented: $creatingGroup) {
            TextField("分组名称", text: $newGroupName)
            Button("创建") {
                if let group = agent.createGroup(name: newGroupName) {
                    if let targetID = pendingMoveSessionID {
                        agent.moveSession(targetID, to: group.id)
                    }
                    expandGroup(group.id)
                }
                pendingMoveSessionID = nil
            }
            Button("取消", role: .cancel) { pendingMoveSessionID = nil }
        }
        .alert("重命名分组", isPresented: Binding(get: { renamingGroup != nil }, set: { if !$0 { renamingGroup = nil } })) {
            TextField("分组名称", text: $groupNameDraft)
            Button("保存") {
                if let group = renamingGroup { agent.renameGroup(group.id, name: groupNameDraft) }
                renamingGroup = nil
            }
            Button("取消", role: .cancel) { renamingGroup = nil }
        }
        .alert(
            closingRemoteTarget.map { target in
                if target.isTerminal { return "关闭电脑端终端页面？" }
                return target.closeOnly ? "关闭电脑端页面？" : "永久删除会话？"
            } ?? "关闭电脑端页面？",
            isPresented: Binding(get: { closingRemoteTarget != nil }, set: { if !$0 { closingRemoteTarget = nil } })
        ) {
            if let target = closingRemoteTarget {
                Button(target.isTerminal || target.closeOnly ? "关闭页面" : "永久删除", role: .destructive) {
                    closingRemoteTarget = nil
                    Task {
                        guard let client = remote.clients[target.hostID] else { return }
                        let payload: JSONValue = target.closeOnly ? .object(["closeOnly": .bool(true)]) : .object([:])
                        let remoteSession = client.session(target.summary)
                        let ok = await remoteSession.command(.sessionRemove, kind: .sessionRemove, payload: payload)
                        if ok {
                            if !target.closeOnly,
                               activeRemote == RemoteSelection(hostID: target.hostID, sessionID: target.summary.id) {
                                activeRemote = nil
                            }
                            await client.refreshLists()
                        } else {
                            closingRemoteError = remoteSession.error ?? "关闭电脑端页面失败，请稍后重试。"
                        }
                    }
                }
            }
            Button("取消", role: .cancel) { closingRemoteTarget = nil }
        } message: {
            if let target = closingRemoteTarget {
                let name = target.summary.title.isEmpty ? "新会话" : target.summary.title
                if target.isTerminal {
                    Text("将关闭电脑 mtty 中的「\(name)」终端标签页，页面内正在运行的进程也会停止。")
                } else if target.closeOnly {
                    Text("将关闭电脑 mtty 中打开的「\(name)」标签页，后续可在终端输入 /resume 恢复会话。")
                } else {
                    Text("将从电脑永久删除会话「\(name)」并关闭对应页面，此操作无法撤销。")
                }
            }
        }
        .alert("操作失败", isPresented: Binding(get: { closingRemoteError != nil }, set: { if !$0 { closingRemoteError = nil } })) {
            Button("知道了", role: .cancel) { closingRemoteError = nil }
        } message: {
            if let message = closingRemoteError {
                Text(message)
            }
        }
        .alert(
            revokingOfflineHost.map { "从账号中删除「\($0.name)」？" } ?? "删除电脑？",
            isPresented: Binding(get: { revokingOfflineHost != nil }, set: { if !$0 { revokingOfflineHost = nil } })
        ) {
            Button("删除", role: .destructive) {
                guard let target = revokingOfflineHost else { return }
                revokingOfflineHost = nil
                revokingHostBusy = true
                Task {
                    let err = await remote.revokeAccountHost(target.hostID)
                    revokingHostBusy = false
                    if let err { closingRemoteError = err }
                }
            }
            Button("取消", role: .cancel) { revokingOfflineHost = nil }
        } message: {
            Text("将从当前 GitHub 账号的远程控制列表中永久移除这台离线电脑。如后续仍需使用，在电脑端重新登录即可。")
        }
    }

    @ViewBuilder
    private var remoteComputersSection: some View {
        HStack(spacing: 6) {
            Text("远程电脑")
                .font(.caption.weight(.semibold))
                .foregroundStyle(.secondary)
            Spacer(minLength: 4)
            Button {
                onSyncRemote()
            } label: {
                Group {
                    if remote.directoryRefreshing {
                        ProgressView().controlSize(.mini)
                    } else {
                        Image(systemName: "arrow.clockwise")
                            .font(.caption.weight(.semibold))
                            .foregroundStyle(.secondary)
                    }
                }
                .frame(width: 34, height: 34)
                .contentShape(Rectangle())
            }
            .buttonStyle(.borderless)
            .disabled(remote.directoryRefreshing)
            .accessibilityLabel("刷新电脑列表")
            .accessibilityIdentifier("refreshRemoteHostsHeader")
        }
        .padding(.horizontal, 12)
        .padding(.top, 2)

        ForEach(remote.hosts) { record in
            if let client = remote.clients[record.id] {
                let desktopHost = isDesktopRemoteHost(client)
                let allItems = remoteSessions(for: client)
                let openItems = desktopHost
                    ? allItems.filter { !$0.archived && $0.projectID != "mtty" }
                    : allItems.filter { isRemoteSessionOpen(client, summary: $0) }
                let scopedItems = openItems.map { ScopedRemoteSessionItem(hostID: record.id, summary: $0) }
                let isExpanded = !isHostCollapsed(record) || !trimmedQuery.isEmpty
                let matchesHost = trimmedQuery.isEmpty
                    || !openItems.isEmpty
                    || record.host.label.localizedCaseInsensitiveContains(trimmedQuery)
                if matchesHost {
                    VStack(alignment: .leading, spacing: 2) {
                        computerHeader(record: record, client: client, count: openItems.count, isExpanded: isExpanded)
                        if isExpanded {
                            if scopedItems.isEmpty {
                                Text(client.ready
                                     ? (desktopHost ? "暂无桌面会话，点右上角 + 可新建" : "暂无打开的页面，可在终端输入 /resume 恢复会话")
                                     : client.connectionDescription)
                                    .font(.caption)
                                    .foregroundStyle(.secondary)
                                    .padding(.leading, 32)
                                    .padding(.trailing, 12)
                                    .padding(.vertical, 6)
                            } else {
                                ForEach(scopedItems) { item in
                                    remoteSessionRow(hostID: item.hostID, summary: item.summary, open: true)
                                }
                                if client.ready && !desktopHost {
                                    Text("历史会话可在终端输入 /resume 恢复")
                                        .font(.caption2)
                                        .foregroundStyle(.tertiary)
                                        .padding(.leading, 28)
                                        .padding(.trailing, 12)
                                        .padding(.top, 2)
                                        .padding(.bottom, 4)
                                }
                            }
                        }
                    }
                    .id("remote-host:\(record.id.uuidString)")
                }
            }
        }

        ForEach(pendingDiscoveredHosts) { host in
            HStack(spacing: 8) {
                Image(systemName: "desktopcomputer")
                    .font(.subheadline)
                    .foregroundStyle(.secondary)
                Text(host.name)
                    .font(.subheadline.weight(.semibold))
                    .lineLimit(1)
                Spacer(minLength: 4)
                ProgressView().controlSize(.mini)
            }
            .padding(.horizontal, 12)
            .padding(.vertical, 8)
            .id("pending-host:\(host.id)")
        }

        ForEach(offlineDiscoveredHosts) { host in
            let lower = host.name.lowercased()
            let offlineHint = (lower.contains("(desktop)") || lower.contains("（desktop）"))
                ? "离线 · 请在电脑端 MiaoDesktop 开启远程控制"
                : "离线 · 请在电脑端 mtty 开启远程控制"
            HStack(spacing: 8) {
                Image(systemName: "desktopcomputer")
                    .font(.subheadline)
                    .foregroundStyle(.tertiary)
                VStack(alignment: .leading, spacing: 1) {
                    Text(host.name)
                        .font(.subheadline.weight(.medium))
                        .foregroundStyle(.secondary)
                        .lineLimit(1)
                    Text(offlineHint)
                        .font(.caption2)
                        .foregroundStyle(.tertiary)
                }
                Spacer(minLength: 4)
                Button {
                    revokingOfflineHost = host
                } label: {
                    Image(systemName: "trash")
                        .font(.caption)
                        .foregroundStyle(.tertiary)
                        .frame(width: 30, height: 30)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.borderless)
                .disabled(revokingHostBusy)
                .accessibilityLabel("从账号中删除「\(host.name)」")
            }
            .padding(.horizontal, 12)
            .padding(.vertical, 6)
            .contextMenu {
                Button(role: .destructive) {
                    revokingOfflineHost = host
                } label: {
                    Label("从账号中删除", systemImage: "trash")
                }
            }
            .id("offline-host:\(host.id)")
        }

        if remote.hosts.isEmpty && pendingDiscoveredHosts.isEmpty && offlineDiscoveredHosts.isEmpty {
            HStack(spacing: 8) {
                VStack(alignment: .leading, spacing: 2) {
                    Text("暂无在线电脑")
                        .font(.caption.weight(.semibold))
                        .foregroundStyle(.secondary)
                    Text("在电脑端 mtty 右上角打开远程控制")
                        .font(.caption2)
                        .foregroundStyle(.secondary)
                    HStack(spacing: 12) {
                        Button {
                            close()
                            onAccount()
                        } label: {
                            Text("查看当前账号 →")
                                .font(.caption2.weight(.medium))
                                .foregroundStyle(Color.blue)
                        }
                        .buttonStyle(.borderless)
                        Button {
                            close()
                            onGuide()
                        } label: {
                            Text("新手手册 →")
                                .font(.caption2.weight(.medium))
                                .foregroundStyle(.secondary)
                        }
                        .buttonStyle(.borderless)
                    }
                    .padding(.top, 2)
                }
                Spacer(minLength: 4)
                Button { onSyncRemote() } label: {
                    Group {
                        if remote.directoryRefreshing {
                            ProgressView().controlSize(.mini)
                        } else {
                            Image(systemName: "arrow.clockwise")
                                .font(.caption.weight(.semibold))
                                .foregroundStyle(.secondary)
                        }
                    }
                    .frame(width: 36, height: 36)
                    .contentShape(Rectangle())
                }
                .buttonStyle(.borderless)
                .disabled(remote.directoryRefreshing)
                .accessibilityLabel("刷新电脑列表")
                .accessibilityIdentifier("refreshRemoteHostsEmpty")
            }
            .padding(.horizontal, 12)
            .padding(.vertical, 8)
        }
    }

    private func computerHeader(record: AuthorizedHost, client: HostClient, count: Int, isExpanded: Bool) -> some View {
        HStack(spacing: 6) {
            Button {
                withAnimation(.snappy(duration: 0.2)) {
                    toggleHostCollapsed(record)
                }
            } label: {
                HStack(spacing: 6) {
                    Image(systemName: isExpanded ? "chevron.down" : "chevron.right")
                        .font(.caption2.weight(.semibold))
                        .foregroundStyle(.secondary)
                        .frame(width: 12)
                    Image(systemName: "desktopcomputer")
                        .font(.subheadline)
                        .foregroundStyle(client.ready ? Color.blue : .secondary)
                    Text(record.host.label)
                        .font(.subheadline.weight(.semibold))
                        .lineLimit(1)
                    Circle()
                        .fill(client.ready ? Color.green : Color.secondary.opacity(0.4))
                        .frame(width: 6, height: 6)
                    Text("\(count)")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                    Spacer(minLength: 4)
                }
                .padding(.vertical, 8)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)

            if !client.ready {
                Button {
                    Task { await client.reconnectNow() }
                } label: {
                    Image(systemName: "arrow.clockwise")
                        .font(.caption.weight(.semibold))
                        .foregroundStyle(.secondary)
                        .frame(width: 30, height: 30)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.borderless)
                .accessibilityLabel("重新连接「\(record.host.label)」")
            }

            if client.ready && client.record.grant.permissions.contains(.sessionCreate) {
                Button {
                    expandHost(record)
                    onCreateRemoteSession(record.id)
                } label: {
                    Image(systemName: "plus")
                        .font(.caption.weight(.semibold))
                        .foregroundStyle(.secondary)
                        .frame(width: 26, height: 26)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel("在电脑「\(record.host.label)」新建会话")
            }
        }
        .padding(.horizontal, 12)
        .padding(.top, 6)
    }

    private struct ScopedRemoteSessionItem: Identifiable {
        let hostID: UUID
        let summary: SessionSummary
        var id: String { "\(hostID.uuidString):\(summary.id)" }
    }

    private func isDesktopRemoteHost(_ client: HostClient) -> Bool {
        let lower = client.record.host.label.lowercased()
        if lower.contains("(desktop)") || lower.contains("（desktop）") {
            return true
        }
        guard client.ready else { return false }
        let hasMtty = client.projects.contains { $0["id"]?.string == "mtty" }
            || client.lists.values.contains { $0.contains { $0.projectID == "mtty" } }
        return !hasMtty
    }

    private func isRemoteSessionOpen(_ client: HostClient, summary: SessionSummary) -> Bool {
        if summary.active { return true }
        return client.sessions[summary.id]?.pending["execution"]?["type"]?.string == "running"
    }

    private func remoteSessionRow(hostID: UUID, summary: SessionSummary, open: Bool = false) -> some View {
        let isSelected = activeRemote == RemoteSelection(hostID: hostID, sessionID: summary.id)
        let isTerminal = summary.projectID == "mtty"
        let client = remote.clients[hostID]
        let canArchive = !isTerminal && client?.ready == true && client?.record.grant.permissions.contains(.sessionRename) == true
        let canDelete = client?.ready == true && client?.record.grant.permissions.contains(.sessionDelete) == true
        let displayTitle = summary.title.isEmpty ? "新会话" : summary.title
        return HStack(spacing: 4) {
            Button {
                activeRemote = RemoteSelection(hostID: hostID, sessionID: summary.id)
                close()
            } label: {
                HStack(spacing: 8) {
                    Image(systemName: isTerminal ? "terminal" : "bubble.left.and.text.bubble.right")
                        .font(.caption)
                        .foregroundStyle(isSelected ? Color.blue : (open ? Color.green : .secondary))
                    Text(displayTitle)
                        .lineLimit(1)
                    Spacer(minLength: 8)
                    if isSelected {
                        Image(systemName: "checkmark")
                            .foregroundStyle(Color.blue)
                    }
                }
                .padding(.vertical, 10)
                .frame(maxWidth: .infinity, alignment: .leading)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)

            if canDelete && isTerminal {
                Button {
                    closingRemoteTarget = RemoteCloseTarget(hostID: hostID, summary: summary, closeOnly: false)
                } label: {
                    Image(systemName: "xmark")
                        .font(.system(size: 11, weight: .semibold))
                        .foregroundStyle(.secondary)
                        .frame(width: 26, height: 26)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel("关闭电脑端终端页面「\(displayTitle)」")
            }
        }
        .padding(.leading, 28)
        .padding(.trailing, canDelete && isTerminal ? 6 : 12)
        .background(
            isSelected ? Color.primary.opacity(0.08) : .clear,
            in: RoundedRectangle(cornerRadius: 10, style: .continuous)
        )
        .contentShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
        .contextMenu {
            if canArchive {
                Button {
                    Task {
                        guard let client else { return }
                        let targetArchived = !summary.archived
                        let remoteSession = client.session(summary)
                        let ok = await remoteSession.command(
                            .sessionArchive,
                            kind: .sessionArchive,
                            payload: .object(["archived": .bool(targetArchived)])
                        )
                        if ok {
                            if targetArchived,
                               activeRemote == RemoteSelection(hostID: hostID, sessionID: summary.id) {
                                activeRemote = nil
                            }
                            await client.refreshLists()
                        } else {
                            closingRemoteError = remoteSession.error ?? "归档会话失败，请稍后重试。"
                        }
                    }
                } label: {
                    Label(
                        summary.archived ? "取消归档" : "归档会话",
                        systemImage: summary.archived ? "tray.and.arrow.up" : "archivebox"
                    )
                }
            }
            if canDelete {
                if isTerminal {
                    Button(role: .destructive) {
                        closingRemoteTarget = RemoteCloseTarget(hostID: hostID, summary: summary, closeOnly: false)
                    } label: {
                        Label("关闭电脑端终端页面", systemImage: "xmark.square")
                    }
                } else {
                    if open {
                        Button {
                            closingRemoteTarget = RemoteCloseTarget(hostID: hostID, summary: summary, closeOnly: true)
                        } label: {
                            Label("关闭电脑端页面", systemImage: "xmark.square")
                        }
                    }
                    Button(role: .destructive) {
                        closingRemoteTarget = RemoteCloseTarget(hostID: hostID, summary: summary, closeOnly: false)
                    } label: {
                        Label("永久删除会话", systemImage: "trash")
                    }
                }
            }
        }
    }

    private func groupHeader(_ group: LocalSessionGroup, count: Int, isExpanded: Bool) -> some View {
        HStack(spacing: 6) {
            Button {
                withAnimation(.snappy(duration: 0.2)) {
                    toggleGroupCollapsed(group.id)
                }
            } label: {
                HStack(spacing: 6) {
                    Image(systemName: isExpanded ? "chevron.down" : "chevron.right")
                        .font(.caption2.weight(.semibold))
                        .foregroundStyle(.secondary)
                        .frame(width: 12)
                    Image(systemName: "folder")
                        .font(.subheadline)
                        .foregroundStyle(.secondary)
                    Text(group.name)
                        .font(.subheadline.weight(.semibold))
                        .lineLimit(1)
                    Text("\(count)")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                    Spacer(minLength: 4)
                }
                .padding(.vertical, 8)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)

            Button {
                expandGroup(group.id)
                activeRemote = nil
                agent.newSession(in: group.id)
                close()
            } label: {
                Image(systemName: "plus")
                    .font(.caption.weight(.semibold))
                    .foregroundStyle(.secondary)
                    .frame(width: 26, height: 26)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel("在「\(group.name)」新建会话")
        }
        .padding(.horizontal, 12)
        .padding(.top, 6)
        .contextMenu {
            Button {
                expandGroup(group.id)
                activeRemote = nil
                agent.newSession(in: group.id)
                close()
            } label: {
                Label("在此分组新建会话", systemImage: "square.and.pencil")
            }
            Button {
                renamingGroup = group
                groupNameDraft = group.name
            } label: {
                Label("重命名分组", systemImage: "pencil")
            }
            Button(role: .destructive) {
                expandGroup(group.id)
                agent.deleteGroup(group.id)
            } label: {
                Label("删除分组", systemImage: "trash")
            }
        }
    }

    private func sessionRow(_ item: LocalSession, indented: Bool = false) -> some View {
        let isSelected = activeRemote == nil && item.id == agent.currentID
        let isRunning = agent.isSessionBusy(item.id)
        return Button {
            activeRemote = nil
            agent.selectSession(item.id)
            close()
        } label: {
            HStack(spacing: 8) {
                Text(item.title.isEmpty ? "新会话" : item.title)
                    .lineLimit(1)
                Spacer(minLength: 8)
                if isRunning {
                    ProgressView()
                        .controlSize(.mini)
                        .accessibilityLabel("正在回复")
                }
                if isSelected {
                    Image(systemName: "checkmark")
                        .foregroundStyle(Color.blue)
                }
            }
            .padding(.leading, indented ? 24 : 12)
            .padding(.trailing, 12)
            .padding(.vertical, 11)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(
                isSelected ? Color.primary.opacity(0.08) : .clear,
                in: RoundedRectangle(cornerRadius: 10, style: .continuous)
            )
            .contentShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
        }
        .buttonStyle(.plain)
        .contextMenu {
            Menu {
                ForEach(agent.groups) { group in
                    Button {
                        agent.moveSession(item.id, to: group.id)
                    } label: {
                        Label {
                            Text(group.name)
                        } icon: {
                            Image(systemName: item.groupID == group.id ? "checkmark" : "folder")
                        }
                    }
                }
                if item.groupID != nil {
                    Button {
                        agent.moveSession(item.id, to: nil)
                    } label: {
                        Label("移出分组", systemImage: "folder.badge.minus")
                    }
                }
                if !agent.groups.isEmpty || item.groupID != nil { Divider() }
                Button {
                    pendingMoveSessionID = item.id
                    newGroupName = ""
                    creatingGroup = true
                } label: {
                    Label("新建分组并移入…", systemImage: "folder.badge.plus")
                }
            } label: {
                Label("移动到分组", systemImage: "folder")
            }
            Button { renaming = item; title = item.title } label: {
                Label("重命名", systemImage: "pencil")
            }
            Button {
                agent.archiveSession(item.id)
            } label: {
                Label("归档", systemImage: "archivebox")
            }
            Button(role: .destructive) { agent.deleteSession(item.id) } label: {
                Label("删除", systemImage: "trash")
            }
        }
    }

    private func drawerRow(_ label: String, _ icon: String, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Label(label, systemImage: icon)
                .font(.system(size: 16))
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.horizontal, 12)
                .padding(.vertical, 11)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
    }
}

private extension Optional where Wrapped == String {
    var isNilOrEmpty: Bool { (self ?? "").isEmpty }
}

private struct ProviderEditor: View {
    @Bindable var agent: LocalAgent
    @Environment(\.dismiss) private var dismiss
    @Environment(\.openURL) private var openURL
    @State private var draft: LocalProvider
    @State private var preset: String
    @State private var oauthLoading = false
    @State private var oauthPrompt: LocalOAuthDevicePrompt?
    @State private var commandCodeKeyInput = ""
    @State private var oauthError: String?
    @State private var oauthSuccessMessage: String?
    @State private var oauthCodeCopied = false
    @State private var oauthTask: Task<Void, Never>?

    init(agent: LocalAgent, item: LocalProvider) {
        self.agent = agent
        _draft = State(initialValue: item)
        let known = LocalPresets.all.first {
            ($0.oauthKind != nil && $0.oauthKind == item.authKind)
                || ($0.oauthKind == nil && item.authKind == .apiKey && $0.baseURL == item.baseURL)
        }?.id
        _preset = State(initialValue: known ?? (item.baseURL.isEmpty ? "" : "custom"))
    }

    private var chosen: LocalPreset? { LocalPresets.named(preset) }

    private var activeOAuthKind: LocalProvider.AuthKind? {
        chosen?.oauthKind ?? (draft.isOAuth ? draft.authKind : nil)
    }

    private var selectableModels: [String] {
        var seen = Set<String>()
        var list: [String] = []
        if !draft.model.isEmpty, seen.insert(draft.model).inserted {
            list.append(draft.model)
        }
        for m in draft.availableModels where !m.isEmpty && seen.insert(m).inserted {
            list.append(m)
        }
        for m in agent.catalogModelIDs(for: draft) where !m.isEmpty && seen.insert(m).inserted {
            list.append(m)
        }
        for m in chosen?.models ?? [] where !m.isEmpty && seen.insert(m).inserted {
            list.append(m)
        }
        return list
    }

    private func apply(_ id: String) {
        cancelOAuth()
        guard let item = LocalPresets.named(id) else {
            if id == "custom" {
                draft.authKind = .apiKey
            }
            return
        }
        draft.name = item.name
        draft.baseURL = item.baseURL
        draft.model = item.defaultModel
        draft.authKind = item.oauthKind ?? .apiKey
        if item.oauthKind != nil {
            draft.availableModels = item.models
        }
    }

    private func cancelOAuth() {
        oauthTask?.cancel()
        oauthTask = nil
        oauthLoading = false
        oauthPrompt = nil
        commandCodeKeyInput = ""
        oauthError = nil
        oauthCodeCopied = false
    }

    private func applyOAuthResult(_ result: LocalOAuthResult, kind: LocalProvider.AuthKind) {
        draft.authKind = kind
        draft.apiKey = result.accessToken
        draft.oauthRefreshToken = result.refreshToken
        draft.oauthExpiresAt = result.expiresAt
        draft.oauthAccountID = result.accountID
        if !result.projectID.isEmpty {
            draft.oauthProjectID = result.projectID
        }
        if !result.modelNames.isEmpty {
            draft.modelNames.merge(result.modelNames) { _, new in new }
        }
        if !result.modelReasoningEfforts.isEmpty {
            draft.modelReasoningEfforts.merge(result.modelReasoningEfforts) { _, new in new }
        }
        if !result.models.isEmpty {
            draft.availableModels = result.models
            if draft.model.isEmpty || !result.models.contains(draft.model) {
                draft.model = result.models[0]
            }
        }
        oauthSuccessMessage = "OAuth 授权成功，点右上角「保存」即可使用"
        UIImpactFeedbackGenerator(style: .medium).impactOccurred()
    }

    private func startOAuth(kind: LocalProvider.AuthKind) {
        cancelOAuth()
        oauthLoading = true
        oauthError = nil
        oauthSuccessMessage = nil
        oauthTask = Task {
            do {
                let prompt = try await LocalOAuthClient.startDeviceAuth(kind: kind)
                guard !Task.isCancelled else { return }
                oauthLoading = false
                oauthPrompt = prompt
                UIPasteboard.general.string = prompt.userCode
                oauthCodeCopied = true

                let result = try await LocalOAuthClient.pollDeviceAuth(prompt)
                guard !Task.isCancelled else { return }
                oauthPrompt = nil
                applyOAuthResult(result, kind: kind)
            } catch is CancellationError {
                oauthLoading = false
                oauthPrompt = nil
            } catch {
                oauthLoading = false
                oauthPrompt = nil
                oauthError = error.localizedDescription
            }
        }
    }

    private func completeCommandCodeOAuth() {
        let key = commandCodeKeyInput.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !key.isEmpty else {
            oauthError = "请先粘贴 Command Code 授权密钥"
            return
        }
        oauthLoading = true
        oauthError = nil
        oauthSuccessMessage = nil
        oauthTask = Task {
            do {
                let result = try await LocalOAuthClient.completeCommandCodeLogin(apiKey: key)
                guard !Task.isCancelled else { return }
                oauthLoading = false
                commandCodeKeyInput = ""
                applyOAuthResult(result, kind: .commandCodeOAuth)
            } catch is CancellationError {
                oauthLoading = false
            } catch {
                oauthLoading = false
                oauthError = error.localizedDescription
            }
        }
    }

    var body: some View {
        NavigationStack {
            Form {
                Section {
                    Picker("服务商", selection: $preset) {
                        Text("选择…").tag("")
                        ForEach(LocalPresets.all) { item in Text(item.name).tag(item.id) }
                        Text("自定义").tag("custom")
                    }
                    .onChange(of: preset) { _, value in apply(value) }
                    .accessibilityIdentifier("localPreset")
                } footer: {
                    Text(oauthFooterText)
                }

                if let oauthKind = activeOAuthKind {
                    Section {
                        if oauthKind == .commandCodeOAuth {
                            commandCodeOAuthSectionBody
                        } else {
                            deviceFlowOAuthSectionBody(kind: oauthKind)
                        }

                        if let oauthSuccessMessage {
                            Text(oauthSuccessMessage)
                                .font(.caption)
                                .foregroundStyle(.green)
                        }
                        if let oauthError {
                            Text(oauthError)
                                .font(.caption)
                                .foregroundStyle(.red)
                        }

                        if !selectableModels.isEmpty {
                            Picker("模型", selection: $draft.model) {
                                ForEach(selectableModels, id: \.self) { item in
                                    Text(agent.displayName(forModelID: item, provider: draft)).tag(item)
                                }
                            }
                        } else {
                            TextField("模型名称", text: $draft.model)
                                .textInputAutocapitalization(.never).autocorrectionDisabled()
                        }
                    } header: {
                        Text(chosen?.name ?? "OAuth 授权")
                    }
                } else {
                    Section {
                        SecureField("API Key", text: $draft.apiKey)
                            .textInputAutocapitalization(.never).autocorrectionDisabled()
                            .accessibilityIdentifier("localAPIKey")
                        if !selectableModels.isEmpty {
                            Picker("模型", selection: $draft.model) {
                                ForEach(selectableModels, id: \.self) { item in
                                    Text(agent.displayName(forModelID: item, provider: draft)).tag(item)
                                }
                            }
                        } else {
                            TextField("模型名称", text: $draft.model)
                                .textInputAutocapitalization(.never).autocorrectionDisabled()
                                .accessibilityIdentifier("localModel")
                        }
                    } header: {
                        Text(chosen?.name ?? "连接")
                    }
                }
                if chosen == nil && !draft.isOAuth {
                    Section {
                        TextField("名称", text: $draft.name)
                        TextField("接口地址", text: $draft.baseURL)
                            .textInputAutocapitalization(.never).autocorrectionDisabled().keyboardType(.URL)
                            .accessibilityIdentifier("localBaseURL")
                        TextField("模型名称", text: $draft.model)
                            .textInputAutocapitalization(.never).autocorrectionDisabled()
                            .accessibilityIdentifier("localModelCustom")
                    } footer: {
                        Text("兼容 OpenAI 的 /chat/completions 接口。")
                    }
                }
                if agent.providers.contains(where: { $0.id == draft.id }) {
                    Section {
                        Button("删除此服务商", role: .destructive) {
                            agent.remove(draft.id)
                            dismiss()
                        }
                    }
                }
            }
            .navigationTitle(draft.model.isEmpty ? "新的服务商" : "编辑服务商")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("取消") {
                        cancelOAuth()
                        dismiss()
                    }
                }
                ToolbarItem(placement: .confirmationAction) {
                    Button("保存") {
                        cancelOAuth()
                        var next = draft
                        if next.name.isEmpty { next.name = next.model }
                        agent.save(next)
                        agent.select(next.id)
                        dismiss()
                    }
                    .disabled(draft.baseURL.isEmpty || draft.apiKey.isEmpty || draft.model.isEmpty)
                    .accessibilityIdentifier("localSave")
                }
            }
            .onDisappear { cancelOAuth() }
            .task { await agent.refreshModelCatalog() }
        }
    }

    private var oauthFooterText: String {
        switch activeOAuthKind {
        case .githubCopilotOAuth, .openaiOAuth:
            return "该服务商支持手机浏览器 OAuth 设备码授权，无需手动找 API Key。"
        case .commandCodeOAuth:
            return "打开 Command Code 浏览器授权页登录后，复制生成的授权密钥粘贴回来即可自动拉取可用模型。"
        case .apiKey, nil:
            return "选好服务商后通常只需填 API Key；上方带（OAuth）的服务商可直接账号登录。"
        }
    }

    @ViewBuilder
    private func deviceFlowOAuthSectionBody(kind: LocalProvider.AuthKind) -> some View {
        if let prompt = oauthPrompt {
            VStack(alignment: .leading, spacing: 12) {
                Text("第一步：复制下方授权码，在浏览器中粘贴并确认登录")
                    .font(.footnote)
                    .foregroundStyle(.secondary)
                HStack {
                    Text(prompt.userCode)
                        .font(.system(.title2, design: .monospaced).weight(.bold))
                        .textSelection(.enabled)
                    Spacer()
                    Button(oauthCodeCopied ? "已复制" : "复制") {
                        UIPasteboard.general.string = prompt.userCode
                        oauthCodeCopied = true
                    }
                    .buttonStyle(.bordered)
                    .controlSize(.small)
                }
                .padding(.vertical, 6)
                .padding(.horizontal, 12)
                .background(Color.blue.opacity(0.08), in: RoundedRectangle(cornerRadius: 12, style: .continuous))

                Button {
                    UIPasteboard.general.string = prompt.userCode
                    oauthCodeCopied = true
                    openURL(prompt.verificationURL)
                } label: {
                    Label("复制授权码并打开浏览器", systemImage: "safari.fill")
                        .font(.subheadline.weight(.semibold))
                        .foregroundStyle(.white)
                        .frame(maxWidth: .infinity)
                        .frame(height: 42)
                        .background(Color.blue, in: Capsule())
                }
                .buttonStyle(.plain)

                HStack(spacing: 8) {
                    ProgressView().controlSize(.small)
                    Text("正在等待浏览器完成授权，完成后将自动返回结果…")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                }

                Button("取消授权", role: .destructive) {
                    cancelOAuth()
                }
                .font(.caption)
            }
            .padding(.vertical, 4)
        } else {
            if !draft.apiKey.isEmpty {
                HStack(spacing: 8) {
                    Image(systemName: "checkmark.circle.fill")
                        .foregroundStyle(.green)
                    Text("已通过 OAuth 完成账号授权")
                        .font(.subheadline.weight(.medium))
                    Spacer()
                }
            }
            Button {
                startOAuth(kind: kind)
            } label: {
                HStack {
                    if oauthLoading {
                        ProgressView().controlSize(.small)
                        Text("正在获取授权码…")
                    } else {
                        Label(draft.apiKey.isEmpty ? "使用浏览器 OAuth 登录" : "重新 OAuth 授权",
                              systemImage: "person.badge.key.fill")
                    }
                }
                .font(.subheadline.weight(.semibold))
                .foregroundStyle(.white)
                .frame(maxWidth: .infinity)
                .frame(height: 42)
                .background(Color.blue, in: Capsule())
            }
            .buttonStyle(.plain)
            .disabled(oauthLoading)
            .padding(.vertical, 4)
        }
    }

    @ViewBuilder
    private var commandCodeOAuthSectionBody: some View {
        VStack(alignment: .leading, spacing: 12) {
            if !draft.apiKey.isEmpty {
                HStack(spacing: 8) {
                    Image(systemName: "checkmark.circle.fill")
                        .foregroundStyle(.green)
                    Text(draft.oauthAccountID.isEmpty ? "已授权 Command Code 账号" : "已授权 · \(draft.oauthAccountID)")
                        .font(.subheadline.weight(.medium))
                    Spacer()
                }
            }
            Button {
                openURL(LocalOAuthClient.commandCodeStudioAuthURL)
            } label: {
                Label("第一步：打开 Command Code 浏览器授权页", systemImage: "safari.fill")
                    .font(.subheadline.weight(.semibold))
                    .foregroundStyle(.blue)
                    .frame(maxWidth: .infinity)
                    .frame(height: 40)
                    .background(Color.blue.opacity(0.10), in: Capsule())
            }
            .buttonStyle(.plain)

            SecureField("第二步：粘贴浏览器中的授权密钥", text: $commandCodeKeyInput)
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()
                .padding(.horizontal, 12)
                .padding(.vertical, 10)
                .background(Color.primary.opacity(0.05), in: RoundedRectangle(cornerRadius: 10, style: .continuous))

            Button {
                completeCommandCodeOAuth()
            } label: {
                HStack {
                    if oauthLoading {
                        ProgressView().controlSize(.small)
                        Text("正在验证并拉取模型…")
                    } else {
                        Label("验证授权并拉取模型", systemImage: "checkmark.seal.fill")
                    }
                }
                .font(.subheadline.weight(.semibold))
                .foregroundStyle(.white)
                .frame(maxWidth: .infinity)
                .frame(height: 42)
                .background(Color.blue, in: Capsule())
            }
            .buttonStyle(.plain)
            .disabled(oauthLoading || commandCodeKeyInput.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
        }
        .padding(.vertical, 4)
    }
}

private struct GuideCopyCommandRow: View {
    let label: String
    let command: String
    @State private var copied = false

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack {
                Text(label)
                    .font(.caption.weight(.semibold))
                    .foregroundStyle(.secondary)
                Spacer()
                Button {
                    UIPasteboard.general.string = command
                    UIImpactFeedbackGenerator(style: .light).impactOccurred()
                    copied = true
                    Task {
                        try? await Task.sleep(for: .seconds(1.5))
                        copied = false
                    }
                } label: {
                    Label(copied ? "已复制" : "复制", systemImage: copied ? "checkmark" : "doc.on.doc")
                        .font(.caption2.weight(.medium))
                        .foregroundStyle(copied ? Color.green : Color.blue)
                }
                .buttonStyle(.plain)
            }
            Text(command)
                .font(.caption.monospaced())
                .textSelection(.enabled)
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.horizontal, 10)
                .padding(.vertical, 8)
                .background(Color.primary.opacity(0.06), in: RoundedRectangle(cornerRadius: 8, style: .continuous))
        }
        .padding(.vertical, 2)
    }
}

struct UserGuideView: View {
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        NavigationStack {
            List {
                overviewSection
                installMttySection
                installMiaoSection
                connectRemoteSection
                mobileTipsSection
                troubleshootingSection
                onlineDocsSection
            }
            .listStyle(.insetGrouped)
            .navigationTitle("新手使用手册")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .confirmationAction) {
                    Button("完成") { dismiss() }
                }
            }
        }
    }

    private var overviewSection: some View {
        Section("30 秒搞懂三者关系") {
            guideItem(
                icon: "terminal",
                color: .blue,
                title: "mtty（电脑端终端工作台）",
                detail: "装在 Windows / macOS / Linux 电脑上的原生终端窗口，自带编辑器、侧栏和手机远程控制入口。"
            )
            guideItem(
                icon: "sparkles",
                color: .purple,
                title: "miao（电脑端 AI 助手）",
                detail: "在 mtty 里输入 miao 即可启动，能帮你在电脑上读写文件、写代码、跑命令。电脑上已有的 agy / Claude Code / Codex 也同样支持手机远控。"
            )
            guideItem(
                icon: "iphone",
                color: .green,
                title: "手机端 App（随身遥控器）",
                detail: "不连电脑也能直接配 API Key 聊天；打开底部「远程控制」后，随时随地用手机操作电脑上的终端与 AI。"
            )
        }
    }

    private var installMttySection: some View {
        Section {
            guideStep(num: "1", title: "下载电脑安装包", detail: "在电脑浏览器打开 GitHub Releases（最新版），按系统下载对应文件：")
            guideBullet("Windows：下载 .msi 安装包双击安装；若弹出蓝屏 SmartScreen 提示，点「更多信息」→「仍要运行」。")
            guideBullet("macOS：M 芯片选 arm64.zip，Intel 选 x86_64.zip；解压后把 mtty.app 拖进「应用程序」。")
            guideBullet("Linux：Ubuntu/Debian 装 .deb，其余发行版下载 .AppImage 赋予执行权限后打开。")
            if let url = URL(string: "https://github.com/mttydev/mtty/releases/latest") {
                Link(destination: url) {
                    Label("打开 mtty 下载页（GitHub Releases）", systemImage: "arrow.down.circle")
                        .font(.subheadline.weight(.medium))
                }
            }
        } header: {
            Text("第一步：在电脑安装 mtty")
        }
    }

    private var installMiaoSection: some View {
        Section {
            guideStep(num: "1", title: "在 mtty 窗口粘贴一行命令安装", detail: "复制下面对应系统的命令，粘贴进 mtty 终端回车即可：")
            GuideCopyCommandRow(label: "macOS / Linux", command: "curl -fsSL https://mtty.dev/miao/install | bash")
            GuideCopyCommandRow(label: "Windows (PowerShell)", command: "irm https://mtty.dev/miao/install.ps1 | iex")
            guideStep(num: "2", title: "配置第一个模型并启动", detail: "新开一个 mtty 标签页，输入 miao 回车；进去后输入 /accounts 登录账号或粘贴 API Key 就能开始对话。")
            GuideCopyCommandRow(label: "日常更新命令", command: "miao upgrade")
        } header: {
            Text("第二步：在电脑安装 miao")
        }
    }

    private var connectRemoteSection: some View {
        Section {
            guideStep(num: "1", title: "手机端登录 GitHub", detail: "打开本 App 左侧边栏 → 底部打开「远程控制」开关 → 用你的 GitHub 账号登录。")
            guideStep(num: "2", title: "电脑端登录同一个 GitHub 账号", detail: "在电脑打开 mtty，点击窗口右上角的「远程控制」图标，用同一个 GitHub 账号登录并保持开启。")
            guideStep(num: "3", title: "自动发现，点开即用", detail: "无需输 IP 或配内网穿透。几秒后手机侧栏就会出现你的电脑名（绿点表示在线），点开窗口就能实时同步对话。")
        } header: {
            Text("第三步：3 步连上手机远程控制")
        }
    }

    private var mobileTipsSection: some View {
        Section("第四步：手机端高频功能") {
            guideItem(
                icon: "folder.badge.plus",
                color: .blue,
                title: "新建电脑终端与选文件夹",
                detail: "点侧栏电脑名右侧的「+」，像 Apple「文件」一样浏览盘符和子文件夹（含 .local 等隐藏目录），点右上角「确定」即在该目录打开新 mtty 终端。"
            )
            guideItem(
                icon: "cpu",
                color: .indigo,
                title: "识别与切换 Agent / 模型",
                detail: "点输入框右侧模型按钮或右上角「… → Agent / 模型」，自动识别当前是 miao 还是 Antigravity / Claude Code / Codex，直接切换对应模型与推理强度。"
            )
            guideItem(
                icon: "chart.bar.fill",
                color: .teal,
                title: "输入 /usage 查额度用量",
                detail: "在对话中发送 /usage（也支持 /quota、/status、/context），弹出原生进度条卡片显示剩余额度与重置时间。"
            )
            guideItem(
                icon: "photo.on.rectangle.angled",
                color: .orange,
                title: "上传照片、视频与 2GB 大文件",
                detail: "点输入框左下角「+」，可发相册照片/视频或最大 2GB 文件，自动传到电脑并把路径发给 AI。"
            )
            guideItem(
                icon: "paperplane.circle.fill",
                color: .blue,
                title: "立即发送与随时停止",
                detail: "AI 运行中，点输入框上方的蓝色「立即发送」按钮可立即插队发送（等同 Alt+M）；点输入框右下角蓝色停止键可随时终止。"
            )
        }
    }

    private var troubleshootingSection: some View {
        Section("常见问题排查") {
            guideBullet("看不到电脑或显示离线：确认两端登录同一 GitHub 账号且电脑 mtty 未关闭；长按侧栏底部「远程控制」可手动刷新列表。")
            guideBullet("新建窗口看不到全部盘符：请在电脑端更新 mtty 与 miao（运行 miao upgrade）并重启远程服务。")
            guideBullet("提示找不到 miao 命令：安装完成后请新开一个终端标签页让环境变量 PATH 生效。")
        }
    }

    private var onlineDocsSection: some View {
        Section {
            if let url = URL(string: "https://mtty.dev/zh/docs/getting-started/") {
                Link(destination: url) {
                    Label("在浏览器打开官网完整手册 (mtty.dev)", systemImage: "safari")
                        .font(.subheadline.weight(.semibold))
                }
            }
        }
    }

    private func guideItem(icon: String, color: Color, title: String, detail: String) -> some View {
        HStack(alignment: .top, spacing: 12) {
            Image(systemName: icon)
                .font(.system(size: 16, weight: .semibold))
                .foregroundStyle(.white)
                .frame(width: 30, height: 30)
                .background(color, in: RoundedRectangle(cornerRadius: 8, style: .continuous))
                .padding(.top, 2)
            VStack(alignment: .leading, spacing: 3) {
                Text(title)
                    .font(.subheadline.weight(.semibold))
                Text(detail)
                    .font(.footnote)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
        .padding(.vertical, 3)
    }

    private func guideStep(num: String, title: String, detail: String) -> some View {
        HStack(alignment: .top, spacing: 10) {
            Text(num)
                .font(.caption.weight(.bold))
                .foregroundStyle(.white)
                .frame(width: 22, height: 22)
                .background(Color.blue, in: Circle())
                .padding(.top, 1)
            VStack(alignment: .leading, spacing: 3) {
                Text(title)
                    .font(.subheadline.weight(.semibold))
                Text(detail)
                    .font(.footnote)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
        .padding(.vertical, 2)
    }

    private func guideBullet(_ text: String) -> some View {
        HStack(alignment: .top, spacing: 8) {
            Text("•")
                .font(.footnote.weight(.bold))
                .foregroundStyle(.secondary)
            Text(text)
                .font(.footnote)
                .foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
        }
        .padding(.vertical, 1)
    }
}

@MainActor
private struct LocalFileCardList: View {
    let files: [RemoteDownloadedFile]
    let onPreview: (RemoteDownloadedFile) -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            ForEach(files, id: \.localURL) { file in
                LocalFileCard(file: file, onPreview: onPreview)
            }
        }
    }
}

@MainActor
private struct LocalFileCard: View {
    let file: RemoteDownloadedFile
    let onPreview: (RemoteDownloadedFile) -> Void

    private var fileExtension: String {
        (file.name as NSString).pathExtension.lowercased()
    }

    private var iconStyle: (symbol: String, color: Color) {
        fileCardIconStyle(forExtension: fileExtension)
    }

    private var formattedSize: String {
        ByteCountFormatter.string(fromByteCount: file.size, countStyle: .file)
    }

    var body: some View {
        Button {
            UIImpactFeedbackGenerator(style: .light).impactOccurred()
            onPreview(file)
        } label: {
            HStack(spacing: 12) {
                ZStack {
                    RoundedRectangle(cornerRadius: 10, style: .continuous)
                        .fill(iconStyle.color.opacity(0.14))
                        .frame(width: 38, height: 38)
                    Image(systemName: iconStyle.symbol)
                        .font(.system(size: 16, weight: .semibold))
                        .foregroundStyle(iconStyle.color)
                }
                VStack(alignment: .leading, spacing: 2) {
                    Text(file.name)
                        .font(.subheadline.weight(.semibold))
                        .foregroundStyle(.primary)
                        .lineLimit(1)
                        .truncationMode(.middle)
                    HStack(spacing: 6) {
                        if !fileExtension.isEmpty {
                            Text(fileExtension.uppercased())
                        }
                        if !formattedSize.isEmpty {
                            Text("· \(formattedSize)")
                        }
                        Text("· 点击预览")
                    }
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
                }
                Spacer(minLength: 4)
                Image(systemName: "eye")
                    .font(.subheadline.weight(.medium))
                    .foregroundStyle(.secondary)
            }
            .padding(.horizontal, 12)
            .padding(.vertical, 10)
            .background(Color(uiColor: .secondarySystemGroupedBackground), in: RoundedRectangle(cornerRadius: 14, style: .continuous))
            .overlay(
                RoundedRectangle(cornerRadius: 14, style: .continuous)
                    .strokeBorder(Color.primary.opacity(0.10), lineWidth: 0.75)
            )
        }
        .buttonStyle(.borderless)
    }
}

/// Dedicated Account & Remote Control page showing the exact signed-in GitHub
/// account, every registered computer (online & offline), live diagnostics, and
/// one-tap refresh/reconnect or account switching.
private struct AccountSheetView: View {
    @Bindable var remote: AppModel
    @Binding var remoteEnabled: Bool
    @Binding var activeRemote: RemoteSelection?
    var onRefresh: () -> Void
    var onOpenGuide: () -> Void
    @Environment(\.dismiss) private var dismiss
    @Environment(\.openURL) private var openURL
    @State private var confirmSignOut = false
    @State private var advancedHubPresented = false
    @State private var revokingHost: HubDirectoryHost?
    @State private var revokingBusy = false
    @State private var revokeError: String?
    @State private var selectedHubRegion = "cn"
    @State private var showWalletModels = true
    @State private var copiedWalletModel: String?

    private var selectedHubOrigin: String {
        selectedHubRegion == "cn" ? "https://hub.miao.biz" : "https://hub.mtty.dev"
    }

    private var activeDiscoveredHosts: [HubDirectoryHost] {
        remote.discoveredHosts.filter { $0.revokedAt == nil }
    }

    var body: some View {
        NavigationStack {
            Form {
                Section("当前账号") {
                    if remote.accountSignedIn {
                        HStack(spacing: 12) {
                            Image(systemName: "person.crop.circle.fill")
                                .font(.system(size: 36))
                                .foregroundStyle(Color.blue)
                            VStack(alignment: .leading, spacing: 3) {
                                Text(remote.accountProfile?.displayName ?? "GitHub 账号")
                                    .font(.headline)
                                if let email = remote.accountProfile?.email,
                                   email != remote.accountProfile?.displayName {
                                    Text(email)
                                        .font(.subheadline)
                                        .foregroundStyle(.secondary)
                                        .textSelection(.enabled)
                                }
                                if let id = remote.accountProfile?.id {
                                    Text("ID: \(id)")
                                        .font(.caption2.monospaced())
                                        .foregroundStyle(.tertiary)
                                        .textSelection(.enabled)
                                }
                            }
                        }
                        .padding(.vertical, 4)

                        LabeledContent("中继地址") {
                            Text(remote.accountURL.isEmpty ? remote.defaultAccountURL : remote.accountURL)
                                .font(.caption.monospaced())
                                .foregroundStyle(.secondary)
                                .lineLimit(1)
                                .truncationMode(.middle)
                                .textSelection(.enabled)
                        }

                        Button(role: .destructive) {
                            confirmSignOut = true
                        } label: {
                            Label("退出登录 / 切换账号", systemImage: "rectangle.portrait.and.arrow.right")
                        }
                        .disabled(remote.accountBusy)
                    } else {
                        VStack(alignment: .leading, spacing: 6) {
                            Text("登录账号")
                                .font(.headline)
                            Text("登录 miao.biz 国内版可自动同步人民币钱包与内置模型（免配 API Key），同时连接同账号下的电脑远程控制。")
                                .font(.footnote)
                                .foregroundStyle(.secondary)
                        }
                        .padding(.vertical, 4)

                        Picker("服务区域", selection: $selectedHubRegion) {
                            Text("国内版 · miao.biz 钱包").tag("cn")
                            Text("国际版 · mtty.dev").tag("global")
                        }
                        .pickerStyle(.segmented)

                        Button {
                            remoteEnabled = true
                            Task {
                                remote.accountURL = selectedHubOrigin
                                await remote.signInWithOAuth(provider: "github")
                                if remote.accountSignedIn {
                                    onRefresh()
                                } else {
                                    remoteEnabled = false
                                }
                            }
                        } label: {
                            HStack {
                                Label("使用 GitHub 登录", systemImage: "person.crop.circle.badge.checkmark")
                                if remote.accountBusy {
                                    Spacer()
                                    ProgressView().controlSize(.small)
                                }
                            }
                        }
                        .disabled(remote.accountBusy)
                    }

                    if let error = remote.accountError {
                        Label(error, systemImage: "exclamationmark.triangle.fill")
                            .font(.footnote)
                            .foregroundStyle(.red)
                    }
                }

                if remote.accountSignedIn {
                    Section("miao.biz 钱包与内置模型") {
                        if let wallet = remote.walletSnapshot {
                            VStack(alignment: .leading, spacing: 8) {
                                HStack(alignment: .firstTextBaseline) {
                                    VStack(alignment: .leading, spacing: 2) {
                                        HStack(spacing: 6) {
                                            Text(wallet.headlineLabel)
                                                .font(.caption)
                                                .foregroundStyle(.secondary)
                                            MiaoPricingBadge(compact: false)
                                        }
                                        Text(wallet.formattedHeadlineAmount)
                                            .font(.title2.bold().monospacedDigit())
                                    }
                                    Spacer()
                                    Button {
                                        withAnimation(.easeInOut(duration: 0.2)) {
                                            showWalletModels.toggle()
                                        }
                                    } label: {
                                        HStack(spacing: 4) {
                                            Text("\(wallet.models.count) 个模型已就绪")
                                            Image(systemName: showWalletModels ? "chevron.up" : "chevron.down")
                                                .font(.caption2.weight(.semibold))
                                        }
                                        .font(.caption.weight(.medium))
                                        .padding(.horizontal, 8)
                                        .padding(.vertical, 4)
                                        .background(Color.green.opacity(0.14), in: Capsule())
                                        .foregroundStyle(.green)
                                    }
                                    .buttonStyle(.plain)
                                }
                                if let fraction = wallet.usedFraction {
                                    ProgressView(value: fraction)
                                        .tint(.orange)
                                }
                                Text(wallet.detailSummary)
                                    .font(.caption.monospacedDigit())
                                    .foregroundStyle(.secondary)
                                Text("已自动同步至本机模型列表，无需手动配置 API Key 即可直接对话。")
                                    .font(.caption)
                                    .foregroundStyle(.secondary)
                            }
                            .padding(.vertical, 4)

                            DisclosureGroup(isExpanded: $showWalletModels) {
                                if wallet.models.isEmpty {
                                    Text("当前暂无可用模型，请点击下方「刷新钱包余额」同步。")
                                        .font(.caption)
                                        .foregroundStyle(.secondary)
                                } else {
                                    ForEach(wallet.models, id: \.self) { modelID in
                                        Button {
                                            UIPasteboard.general.string = modelID
                                            copiedWalletModel = modelID
                                            Task {
                                                try? await Task.sleep(for: .seconds(1.5))
                                                if copiedWalletModel == modelID {
                                                    copiedWalletModel = nil
                                                }
                                            }
                                        } label: {
                                            HStack(spacing: 8) {
                                                Image(systemName: "cpu")
                                                    .font(.caption)
                                                    .foregroundStyle(.secondary)
                                                Text(modelID)
                                                    .font(.subheadline.monospaced())
                                                    .foregroundStyle(.primary)
                                                    .lineLimit(1)
                                                    .truncationMode(.middle)
                                                Spacer(minLength: 6)
                                                if copiedWalletModel == modelID {
                                                    Text("已复制")
                                                        .font(.caption2.weight(.medium))
                                                        .foregroundStyle(.green)
                                                } else {
                                                    Image(systemName: "doc.on.doc")
                                                        .font(.caption2)
                                                        .foregroundStyle(.tertiary)
                                                }
                                            }
                                            .contentShape(Rectangle())
                                        }
                                        .buttonStyle(.plain)
                                    }
                                }
                            } label: {
                                Label("可用模型清单（\(wallet.models.count)）", systemImage: "list.bullet.rectangle")
                                    .font(.subheadline)
                            }

                            if URL(string: wallet.topupURL) != nil {
                                Button {
                                    Task {
                                        if let url = await remote.authorizedTopupURL(customURL: wallet.topupURL) {
                                            openURL(url)
                                        }
                                    }
                                } label: {
                                    Label("去网页充值 ↗", systemImage: "creditcard")
                                }
                            }

                            Button {
                                Task { await remote.syncMiaoWallet() }
                            } label: {
                                HStack {
                                    Label("刷新钱包余额", systemImage: "arrow.triangle.2.circlepath")
                                    if remote.walletBusy {
                                        Spacer()
                                        ProgressView().controlSize(.small)
                                    }
                                }
                            }
                            .disabled(remote.walletBusy)
                        } else if remote.isMiaoBizAccount {
                            if remote.walletBusy {
                                HStack(spacing: 8) {
                                    ProgressView().controlSize(.small)
                                    Text("正在同步 miao.biz 钱包与内置模型…")
                                        .font(.footnote)
                                        .foregroundStyle(.secondary)
                                }
                            } else {
                                if let walletError = remote.walletError {
                                    Text(walletError)
                                        .font(.footnote)
                                        .foregroundStyle(.red)
                                }
                                Button {
                                    Task { await remote.syncMiaoWallet() }
                                } label: {
                                    Label("同步 miao.biz 钱包与模型", systemImage: "creditcard")
                                }
                            }
                        } else {
                            Text("当前登录的是国际版中继（\(remote.accountURL.isEmpty ? remote.defaultAccountURL : remote.accountURL)）。如需查看人民币钱包并免配 API 使用内置模型，可退出后切换到「国内版 · miao.biz」登录。")
                                .font(.footnote)
                                .foregroundStyle(.secondary)
                        }
                    }

                    Section("远程控制") {
                        Toggle(isOn: Binding(
                            get: { remoteEnabled },
                            set: { next in
                                remoteEnabled = next
                                if next {
                                    onRefresh()
                                } else {
                                    activeRemote = nil
                                }
                            }
                        )) {
                            Label("开启远程控制", systemImage: "desktopcomputer")
                        }

                        Button {
                            onRefresh()
                        } label: {
                            HStack {
                                Label("刷新电脑列表并重连", systemImage: "arrow.clockwise")
                                Spacer()
                                if remote.directoryRefreshing {
                                    ProgressView().controlSize(.small)
                                }
                            }
                        }
                        .disabled(remote.directoryRefreshing || remote.accountBusy)
                        .accessibilityIdentifier("accountRefreshRemote")
                    }

                    Section {
                        if activeDiscoveredHosts.isEmpty {
                            VStack(alignment: .leading, spacing: 6) {
                                Text("该账号下暂无已注册电脑")
                                    .font(.subheadline.weight(.medium))
                                    .foregroundStyle(.secondary)
                                Text("请确认电脑端 mtty 已使用上方同一个 GitHub 账号登录，并打开右上角「远程控制」开关。")
                                    .font(.footnote)
                                    .foregroundStyle(.secondary)
                            }
                            .padding(.vertical, 4)
                        } else {
                            ForEach(activeDiscoveredHosts) { host in
                                let client = remote.hosts
                                    .first(where: { $0.host.target.hostID == host.hostID })
                                    .flatMap { remote.clients[$0.id] }
                                HStack(spacing: 10) {
                                    Image(systemName: "desktopcomputer")
                                        .foregroundStyle(host.online ? Color.blue : .secondary)
                                    VStack(alignment: .leading, spacing: 3) {
                                        Text(host.name)
                                            .font(.subheadline.weight(.semibold))
                                        if let client, client.ready {
                                            Text("在线 · 已连接")
                                                .font(.caption)
                                                .foregroundStyle(.green)
                                        } else if host.online {
                                            Text(client?.connectionDescription ?? "在线 · 正在连接…")
                                                .font(.caption)
                                                .foregroundStyle(.orange)
                                        } else {
                                            Text("离线 · 请在电脑端 mtty 打开远程控制")
                                                .font(.caption)
                                                .foregroundStyle(.secondary)
                                        }
                                        if let error = client?.error {
                                            Text(error)
                                                .font(.caption2)
                                                .foregroundStyle(.red)
                                        }
                                    }
                                    Spacer(minLength: 4)
                                    if host.online, let client, !client.ready {
                                        Button("重连") {
                                            Task { await client.reconnectNow() }
                                        }
                                        .buttonStyle(.bordered)
                                        .controlSize(.small)
                                    } else if !host.online {
                                        Button("删除", role: .destructive) {
                                            revokingHost = host
                                        }
                                        .buttonStyle(.bordered)
                                        .controlSize(.small)
                                        .disabled(revokingBusy)
                                    }
                                }
                                .padding(.vertical, 2)
                                .swipeActions(edge: .trailing, allowsFullSwipe: false) {
                                    Button("删除", role: .destructive) {
                                        revokingHost = host
                                    }
                                    .disabled(revokingBusy)
                                }
                            }
                        }
                    } header: {
                        Text("账号中的电脑（\(activeDiscoveredHosts.count)）")
                    }

                    Section {
                        Button {
                            advancedHubPresented = true
                        } label: {
                            Label("高级中继与扫码配对", systemImage: "qrcode.viewfinder")
                        }
                        Button {
                            onOpenGuide()
                        } label: {
                            Label("查看连接排查手册", systemImage: "book.closed")
                        }
                    }
                } else {
                    Section {
                        Button {
                            advancedHubPresented = true
                        } label: {
                            Label("自建中继 / 扫码配对", systemImage: "qrcode.viewfinder")
                        }
                        Button {
                            onOpenGuide()
                        } label: {
                            Label("查看连接排查手册", systemImage: "book.closed")
                        }
                    }
                }
            }
            .navigationTitle("账号与远程控制")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .confirmationAction) {
                    Button("完成") { dismiss() }
                }
            }
            .onAppear {
                if remote.accountSignedIn {
                    onRefresh()
                }
            }
            .sheet(isPresented: $advancedHubPresented) {
                HubAccountView(model: remote)
            }
            .alert("退出当前账号？", isPresented: $confirmSignOut) {
                Button("退出登录", role: .destructive) {
                    remoteEnabled = false
                    activeRemote = nil
                    Task { await remote.signOut() }
                }
                Button("取消", role: .cancel) {}
            } message: {
                Text("退出后将断开所有远程电脑连接，你可以随时重新登录或切换其他 GitHub 账号。")
            }
            .alert(
                revokingHost.map { "从账号中删除「\($0.name)」？" } ?? "删除电脑？",
                isPresented: Binding(get: { revokingHost != nil }, set: { if !$0 { revokingHost = nil } })
            ) {
                Button("删除", role: .destructive) {
                    guard let target = revokingHost else { return }
                    revokingHost = nil
                    revokingBusy = true
                    if let matching = remote.hosts.first(where: { $0.host.target.hostID == target.hostID }),
                       activeRemote?.hostID == matching.id {
                        activeRemote = nil
                    }
                    Task {
                        let err = await remote.revokeAccountHost(target.hostID)
                        revokingBusy = false
                        if let err { revokeError = err }
                    }
                }
                Button("取消", role: .cancel) { revokingHost = nil }
            } message: {
                Text("将从当前 GitHub 账号的远程控制列表中永久移除这台电脑。如后续仍需使用，在电脑端重新登录即可。")
            }
            .alert("删除失败", isPresented: Binding(get: { revokeError != nil }, set: { if !$0 { revokeError = nil } })) {
                Button("知道了", role: .cancel) { revokeError = nil }
            } message: {
                if let revokeError { Text(revokeError) }
            }
        }
    }
}

struct MiaoPricingBadge: View {
    var compact: Bool = true
    @State private var detailPresented = false

    var body: some View {
        TimelineView(.periodic(from: .now, by: 30)) { context in
            let window = MiaoPricingWindow.current(at: context.date)
            let tint: Color = window.isPeak ? .orange : .green
            Button {
                detailPresented = true
            } label: {
                HStack(spacing: 4) {
                    Circle()
                        .fill(tint)
                        .frame(width: 5, height: 5)
                    Text(compact ? window.shortLabel : window.badgeLabel)
                        .font(.system(size: 11, weight: .semibold))
                        .lineLimit(1)
                }
                .fixedSize()
                .padding(.horizontal, compact ? 7 : 8)
                .padding(.vertical, 3)
                .background(tint.opacity(0.14), in: Capsule())
                .foregroundStyle(tint)
            }
            .buttonStyle(.plain)
            .accessibilityLabel(window.isPeak ? "当前峰时计费" : "当前谷时半价计费")
            .alert(window.isPeak ? "当前：峰时计费" : "当前：谷时半价", isPresented: $detailPresented) {
                Button("知道了", role: .cancel) {}
            } message: {
                Text("\(window.rateSummary)\n\(window.nextChangeText)\n\n\(window.scheduleNote)")
            }
        }
    }
}

private struct ProviderBalanceSheet: View {
    @Bindable var agent: LocalAgent
    @Bindable var remote: AppModel
    let onOpenProviders: () -> Void

    @Environment(\.dismiss) private var dismiss
    @Environment(\.openURL) private var openURL
    @State private var selectedProviderID: UUID?

    private var activeTarget: LocalProvider? {
        if let id = selectedProviderID, let match = agent.providers.first(where: { $0.id == id }) {
            return match
        }
        if let id = agent.selectedID, let match = agent.providers.first(where: { $0.id == id }) {
            return match
        }
        return agent.providers.first
    }

    private func providerDisplayName(_ item: LocalProvider) -> String {
        let name = item.name.trimmingCharacters(in: .whitespacesAndNewlines)
        if !name.isEmpty { return name }
        if let preset = LocalPresets.matching(provider: item) { return preset.name }
        return item.model.isEmpty ? "未命名服务商" : item.model
    }

    private func authTag(_ item: LocalProvider, kind: ProviderBalanceKind) -> String {
        if kind == .miaoWallet { return "官方钱包" }
        switch item.authKind {
        case .githubCopilotOAuth, .openaiOAuth, .commandCodeOAuth:
            return "OAuth"
        case .apiKey:
            return "API Key"
        }
    }

    private func snapshot(for item: LocalProvider, kind: ProviderBalanceKind) -> ProviderBalanceSnapshot? {
        if kind == .miaoWallet {
            return remote.walletSnapshot.map { ProviderBalance.fromMiaoWallet($0) }
        }
        if let cached = agent.providerBalances[item.id] {
            return cached
        }
        if !ProviderBalance.supportsLiveQuery(for: kind) {
            return ProviderBalance.consoleOnlySnapshot(kind: kind, baseURL: item.baseURL)
        }
        return nil
    }

    private func isLoading(_ item: LocalProvider, kind: ProviderBalanceKind) -> Bool {
        if kind == .miaoWallet { return remote.walletBusy }
        return agent.providerBalanceLoading.contains(item.id)
    }

    private func errorMessage(for item: LocalProvider, kind: ProviderBalanceKind) -> String? {
        if kind == .miaoWallet { return remote.walletError }
        return agent.providerBalanceErrors[item.id]
    }

    private func refresh(_ item: LocalProvider, force: Bool) async {
        let kind = agent.balanceKind(for: item)
        if kind == .miaoWallet {
            await remote.syncMiaoWallet()
        } else {
            await agent.refreshProviderBalance(for: item.id, force: force)
        }
    }

    var body: some View {
        NavigationStack {
            ScrollView {
                VStack(alignment: .leading, spacing: 14) {
                    if agent.providers.isEmpty {
                        emptyCard
                    } else {
                        if agent.providers.count > 1 {
                            ScrollView(.horizontal, showsIndicators: false) {
                                HStack(spacing: 8) {
                                    ForEach(agent.providers) { item in
                                        let kind = agent.balanceKind(for: item)
                                        let selected = item.id == activeTarget?.id
                                        Button {
                                            selectedProviderID = item.id
                                            Task { await refresh(item, force: false) }
                                        } label: {
                                            HStack(spacing: 5) {
                                                Text(providerDisplayName(item))
                                                    .font(.subheadline.weight(selected ? .semibold : .regular))
                                                    .lineLimit(1)
                                                Text(authTag(item, kind: kind))
                                                    .font(.caption2.weight(.medium))
                                                    .padding(.horizontal, 5)
                                                    .padding(.vertical, 2)
                                                    .background(
                                                        (selected ? Color.white.opacity(0.22) : Color.secondary.opacity(0.14)),
                                                        in: Capsule()
                                                    )
                                            }
                                            .padding(.horizontal, 12)
                                            .padding(.vertical, 8)
                                            .background(
                                                selected ? Color.accentColor : Color(uiColor: .secondarySystemGroupedBackground),
                                                in: Capsule()
                                            )
                                            .foregroundStyle(selected ? .white : .primary)
                                        }
                                        .buttonStyle(.plain)
                                    }
                                }
                                .padding(.horizontal, 2)
                            }
                        }

                        if let target = activeTarget {
                            balanceDetailCard(for: target)
                        }
                    }

                    Button {
                        onOpenProviders()
                    } label: {
                        HStack {
                            Label("管理服务商与 OAuth 登录", systemImage: "slider.horizontal.3")
                            Spacer()
                            Image(systemName: "chevron.right")
                                .font(.caption.weight(.semibold))
                                .foregroundStyle(.tertiary)
                        }
                        .padding(14)
                        .background(Color(uiColor: .secondarySystemGroupedBackground), in: RoundedRectangle(cornerRadius: 16, style: .continuous))
                    }
                    .buttonStyle(.plain)
                }
                .padding(16)
            }
            .background(Color(uiColor: .systemGroupedBackground).ignoresSafeArea())
            .navigationTitle("余额与配额")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .confirmationAction) {
                    Button("完成") { dismiss() }
                }
            }
            .task {
                if selectedProviderID == nil {
                    selectedProviderID = agent.selectedID ?? agent.providers.first?.id
                }
                if let target = activeTarget {
                    await refresh(target, force: false)
                }
            }
        }
    }

    private var emptyCard: some View {
        VStack(alignment: .leading, spacing: 10) {
            Text("尚未配置模型服务商")
                .font(.headline)
            Text("登录 miao.biz 账号，或添加第三方 OAuth（GitHub Copilot / ChatGPT Plus / Command Code）与 API Key 后，即可在此查看余额与配额。")
                .font(.subheadline)
                .foregroundStyle(.secondary)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(16)
        .background(Color(uiColor: .secondarySystemGroupedBackground), in: RoundedRectangle(cornerRadius: 18, style: .continuous))
    }

    @ViewBuilder
    private func balanceDetailCard(for item: LocalProvider) -> some View {
        let kind = agent.balanceKind(for: item)
        let snap = snapshot(for: item, kind: kind)
        let loading = isLoading(item, kind: kind)
        let error = errorMessage(for: item, kind: kind)
        let billingURL = snap?.billingURL ?? ProviderBalance.billingURL(for: kind, baseURL: item.baseURL, walletTopupURL: remote.walletSnapshot?.topupURL)
        let billingTitle = snap?.billingButtonTitle ?? ProviderBalance.billingActionTitle(for: kind)

        VStack(alignment: .leading, spacing: 14) {
            HStack(alignment: .top) {
                VStack(alignment: .leading, spacing: 4) {
                    HStack(spacing: 6) {
                        Text(providerDisplayName(item))
                            .font(.headline)
                        Text(authTag(item, kind: kind))
                            .font(.caption2.weight(.semibold))
                            .padding(.horizontal, 7)
                            .padding(.vertical, 3)
                            .background(Color.accentColor.opacity(0.14), in: Capsule())
                            .foregroundStyle(Color.accentColor)
                    }
                    if !item.model.isEmpty {
                        Text("当前模型：\(agent.displayName(forModelID: item.model, provider: item))")
                            .font(.caption)
                            .foregroundStyle(.secondary)
                    }
                }
                Spacer()
                if kind == .miaoWallet {
                    MiaoPricingBadge(compact: false)
                }
            }

            Divider().opacity(0.5)

            if loading && snap == nil {
                HStack(spacing: 10) {
                    ProgressView()
                    Text("正在查询实时余额与配额…")
                        .font(.subheadline)
                        .foregroundStyle(.secondary)
                }
                .padding(.vertical, 8)
            } else if let snap {
                VStack(alignment: .leading, spacing: 10) {
                    Text(snap.headlineLabel)
                        .font(.caption)
                        .foregroundStyle(.secondary)
                    Text(snap.headlineValue)
                        .font(.system(size: 30, weight: .bold).monospacedDigit())
                    if let fraction = snap.usedFraction {
                        ProgressView(value: fraction)
                            .tint(fraction >= 0.85 ? .red : .orange)
                    }
                    Text(snap.detailSummary)
                        .font(.footnote.monospacedDigit())
                        .foregroundStyle(.secondary)

                    if !snap.items.isEmpty {
                        VStack(spacing: 8) {
                            ForEach(snap.items) { row in
                                VStack(alignment: .leading, spacing: 4) {
                                    HStack {
                                        Text(row.label)
                                            .font(.subheadline)
                                            .foregroundStyle(.secondary)
                                        Spacer()
                                        Text(row.value)
                                            .font(.subheadline.weight(.semibold).monospacedDigit())
                                    }
                                    if let p = row.progress {
                                        ProgressView(value: p)
                                            .tint(p >= 0.85 ? .red : .accentColor)
                                    }
                                    if let note = row.note, !note.isEmpty {
                                        Text(note)
                                            .font(.caption2)
                                            .foregroundStyle(.secondary)
                                    }
                                }
                                .padding(10)
                                .background(Color(uiColor: .tertiarySystemGroupedBackground), in: RoundedRectangle(cornerRadius: 12, style: .continuous))
                            }
                        }
                        .padding(.top, 4)
                    }
                }
            } else {
                Text("点击下方「刷新余额与配额」查询当前服务商的实时额度。")
                    .font(.subheadline)
                    .foregroundStyle(.secondary)
            }

            if let error, !error.isEmpty {
                Label(error, systemImage: "exclamationmark.triangle.fill")
                    .font(.footnote)
                    .foregroundStyle(.red)
                    .padding(10)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .background(Color.red.opacity(0.08), in: RoundedRectangle(cornerRadius: 12, style: .continuous))
            }

            HStack(spacing: 10) {
                if ProviderBalance.supportsLiveQuery(for: kind) {
                    Button {
                        Task { await refresh(item, force: true) }
                    } label: {
                        HStack(spacing: 6) {
                            if loading {
                                ProgressView().controlSize(.small)
                            } else {
                                Image(systemName: "arrow.clockwise")
                            }
                            Text(loading ? "查询中…" : "刷新余额")
                                .font(.subheadline.weight(.semibold))
                        }
                        .frame(maxWidth: .infinity)
                        .padding(.vertical, 10)
                        .background(Color.accentColor.opacity(0.14), in: RoundedRectangle(cornerRadius: 12, style: .continuous))
                        .foregroundStyle(Color.accentColor)
                    }
                    .buttonStyle(.plain)
                    .disabled(loading)
                }

                if let billingURL {
                    Button {
                        if kind == .miaoWallet {
                            Task {
                                if let url = await remote.authorizedTopupURL(customURL: billingURL.absoluteString) {
                                    openURL(url)
                                }
                            }
                        } else {
                            openURL(billingURL)
                        }
                    } label: {
                        HStack(spacing: 6) {
                            Image(systemName: "safari")
                            Text(billingTitle)
                                .font(.subheadline.weight(.semibold))
                                .lineLimit(1)
                        }
                        .frame(maxWidth: .infinity)
                        .padding(.vertical, 10)
                        .background(Color.accentColor, in: RoundedRectangle(cornerRadius: 12, style: .continuous))
                        .foregroundStyle(.white)
                    }
                    .buttonStyle(.plain)
                }
            }
        }
        .padding(16)
        .background(Color(uiColor: .secondarySystemGroupedBackground), in: RoundedRectangle(cornerRadius: 18, style: .continuous))
    }
}

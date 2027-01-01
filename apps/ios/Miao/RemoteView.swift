import SwiftUI
import UIKit
import AVFoundation
import ImageIO
import Photos
import PhotosUI
import QuickLook
import UniformTypeIdentifiers
import WebKit
import MiaoCore

/// The drawer reads as its own surface: one system step away from the page
/// behind it, so the conversation and the list never merge into one plane.
let drawerSurface = Color(uiColor: .secondarySystemBackground)

@MainActor
struct RemoteView: View {
    @Bindable var model: AppModel
    @Environment(\.scenePhase) private var phase
    @Environment(\.horizontalSizeClass) private var sizeClass
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var sceneID = UUID()
    @State private var hostID: UUID?
    /// Scene-scoped so a cold launch or a second iPad window returns to the
    /// Session the reader was last in, not whichever list row is first.
    @SceneStorage("miao.selectedHost") private var storedHost = ""
    @SceneStorage("miao.selectedSession") private var storedSession = ""
    @State private var sidebarAutoOpened = false
    @State private var pairing = false
    @State private var accountPresented = false
    @State private var providersHost: UUID?
    @State private var search = ""
    @State private var deleteTarget: SessionSummary?
    @AppStorage("miao.showArchived") private var showArchived = false
    @State private var settingsPresented = false
    @State private var invitation = ""
    @State private var attached: UUID?
    @State private var attachEpoch = 0
    @State private var notificationSession: NotificationDestination?
    @State private var sidebarVisible = false
    @State private var sessionID: String?
    @State private var pendingDeepLink: DeepLinkTarget?
    @State private var creating = false
    @State private var forgetConfirmation = false
    @State private var hostToForget: AuthorizedHost?

    var body: some View {
        layout
        .task {
            if sizeClass == .regular, !sidebarAutoOpened {
                sidebarAutoOpened = true
                sidebarVisible = true
            }
            model.scene(sceneID, phase: phase)
            await model.load()
            applyNotification()
            if let value = AppTestConfiguration.invitation {
                invitation = value
                if model.accountSignedIn || AppTestConfiguration.allowLegacyTransport { pairing = true }
                else { accountPresented = true }
            }
            if hostID == nil {
                if let restored = UUID(uuidString: storedHost),
                   model.hosts.contains(where: { $0.id == restored }) {
                    hostID = restored
                } else {
                    hostID = model.hosts.first?.id
                }
            }
            if sessionID == nil, !storedSession.isEmpty { sessionID = storedSession }
            consumeDeepLink()
            await attach()
        }
        .onChange(of: hostID) { _, value in
            storedHost = value?.uuidString ?? ""
            Task { await attach() }
        }
        .onChange(of: sessionID) { _, value in storedSession = value ?? "" }
        .onChange(of: sizeClass) { _, value in
            if value == .regular, !sidebarAutoOpened {
                sidebarAutoOpened = true
                sidebarVisible = true
            }
        }
        .onChange(of: model.notificationHostID) { _, value in
            applyNotification()
        }
        .onChange(of: model.notificationDestination?.id) { _, _ in
            applyNotification()
        }
        .sheet(item: $notificationSession) { destination in
            if let client = model.clients[destination.hostID] {
                NavigationStack {
                    SessionView(client: client, session: client.session(destination.summary), onClosed: { notificationSession = nil })
                        .toolbar { ToolbarItem(placement: .confirmationAction) { Button("关闭") { notificationSession = nil } } }
                }
            }
        }
        .sheet(isPresented: Binding(get: { providersHost != nil }, set: { if !$0 { providersHost = nil } })) {
            if let id = providersHost, let client = model.clients[id] {
                ProvidersView(client: client)
            }
        }
        .onChange(of: model.connectionEpoch) { _, _ in Task { await attach() } }
        .onChange(of: model.hosts.map(\.id)) { _, ids in
            if hostID == nil || !ids.contains(hostID!) { hostID = ids.first; sessionID = nil }
            consumeDeepLink()
        }
        .onChange(of: phase) { _, value in
            if value == .active { applyNotification() }
            model.scene(sceneID, phase: value)
            Task { if let attached { await model.clients[attached]?.scene(sceneID, phase: value) } }
        }
        .task(id: phase) {
            guard phase == .active else { return }
            var cycle = 0
            while !Task.isCancelled {
                await model.refreshDirectory()
                for client in model.clients.values where client.record.accountID != nil {
                    await client.scene(sceneID, phase: .active)
                    // The sidebar is the only consumer of list and inbox data,
                    // so skip their per-project reloads while it stays closed.
                    if client.ready, sidebarVisible || cycle % 3 == 0 {
                        await client.refreshLists()
                    }
                }
                if sidebarVisible || cycle % 3 == 0 {
                    for client in model.clients.values where client.ready {
                        await client.loadInbox()
                    }
                    await model.refreshBadge()
                }
                cycle += 1
                do { try await Task.sleep(for: .seconds(10)) } catch { return }
            }
        }
        .onDisappear {
            model.removeScene(sceneID)
            let previous = attached
            Task { if let previous { await model.clients[previous]?.removeScene(sceneID) } }
        }
        .onOpenURL { url in
            if let target = DeepLinkTarget(url: url) {
                pendingDeepLink = target
                consumeDeepLink()
                return
            }
            // The OAuth callback is consumed by ASWebAuthenticationSession.
            if url.host?.lowercased() == "auth" { return }
            invitation = url.absoluteString
            if model.accountSignedIn || AppTestConfiguration.allowLegacyTransport { pairing = true }
            else { accountPresented = true }
        }
        .overlay {
            if model.notificationOpening {
                ZStack {
                    Color.black.opacity(0.15).ignoresSafeArea()
                    ProgressView("正在打开通知…")
                        .padding(20)
                        .background(.regularMaterial, in: RoundedRectangle(cornerRadius: 14))
                }
                .accessibilityElement(children: .combine)
            }
        }
        .sheet(isPresented: $accountPresented, onDismiss: {
            if !invitation.isEmpty, model.accountSignedIn { pairing = true }
        }) { HubAccountView(model: model) }
        .sheet(isPresented: $pairing, onDismiss: { invitation = "" }) { PairingView(model: model, initialURI: $invitation) }
        .fullScreenCover(isPresented: $settingsPresented) {
            MiaoSettingsView(
                showsArchived: true,
                remote: model,
                onOpenRemoteSession: { targetHostID, targetSessionID in
                    settingsPresented = false
                    self.hostID = targetHostID
                    self.sessionID = targetSessionID
                    setSidebar(false)
                }
            )
        }
        .sheet(isPresented: $creating) {
            if let hostID, let client = model.clients[hostID] {
                CreateSessionView(client: client) { created in
                    self.hostID = client.record.id
                    sessionID = created
                    setSidebar(false)
                }
            }
        }
        .confirmationDialog("从这台设备移除电脑？", isPresented: $forgetConfirmation, titleVisibility: .visible, presenting: hostToForget) { record in
            Button("移除", role: .destructive) {
                Task {
                    await model.forget(record.id)
                    if hostID == record.id, !model.hosts.contains(where: { $0.id == record.id }) {
                        hostID = model.hosts.first?.id
                        sessionID = nil
                    }
                }
            }
            Button("取消", role: .cancel) {}
        } message: { record in
            Text("将从本机移除「\(record.host.label)」及其缓存，电脑上的任务继续运行。账号电脑不会自动重新添加，可在中继账号中点击「连接我的电脑」恢复。要撤销授权，请在电脑的设备接入界面操作。")
        }
    }

    /// The drawer's one motion: the scrim, the panel and the hairline on its
    /// edge share this curve, so nothing leaves the screen ahead of the text.
    private var sidebarAnimation: Animation? {
        reduceMotion ? nil : .timingCurve(0.22, 1, 0.36, 1, duration: 0.3)
    }

    private func setSidebar(_ visible: Bool) {
        withAnimation(sidebarAnimation) { sidebarVisible = visible }
    }

    /// iPhone keeps the overlay drawer; regular-width layouts (iPad) get a real
    /// leading column so the session area is not covered.
    @ViewBuilder private var layout: some View {
        if sizeClass == .regular {
            HStack(spacing: 0) {
                if sidebarVisible {
                    sidebarPanel
                        .transition(.opacity)
                }
                mainContent
            }
            .animation(sidebarAnimation, value: sidebarVisible)
        } else {
            GeometryReader { geo in
                let panelWidth = min(geo.size.width * 0.82, 330)
                ZStack(alignment: .leading) {
                    mainContent
                        .offset(x: sidebarVisible ? panelWidth : 0)
                        .allowsHitTesting(!sidebarVisible)
                        .accessibilityHidden(sidebarVisible)
                    if sidebarVisible {
                        HStack(spacing: 0) {
                            Spacer().frame(width: panelWidth)
                            Color.clear.contentShape(Rectangle()).onTapGesture { setSidebar(false) }
                        }
                        .frame(maxHeight: .infinity)
                        sidebarPanel
                            .frame(width: panelWidth)
                            .frame(maxHeight: .infinity)
                            .transition(
                                .asymmetric(
                                    insertion: .move(edge: .leading),
                                    removal: .move(edge: .leading)
                                )
                            )
                    }
                }
                .animation(sidebarAnimation, value: sidebarVisible)
            }
        }
    }

    @ViewBuilder private var mainContent: some View {
        NavigationStack {
            Group {
                if let hostID, let client = model.clients[hostID] {
                    sessionContent(client)
                        .onAppear {
                            ensureSelection(client)
                        }
                        .onChange(of: sessionCount(client)) { _, count in
                            if count > 0 { ensureSelection(client) }
                        }
                } else {
                    ContentUnavailableView {
                        Label("随时接回会话", systemImage: "bubble.left.and.bubble.right")
                    } description: {
                        Text("登录同一账号后，这台电脑的会话会出现在侧栏里。")
                    } actions: {
                        Button("中继账号") { accountPresented = true }
                            .buttonStyle(.bordered).accessibilityIdentifier("emptyHubAccount")
                        Button("连接电脑") { pairing = true }.buttonStyle(.borderedProminent)
                    }
                }
            }
            .toolbar {
                ToolbarItem(placement: .topBarLeading) {
                    Button {
                        setSidebar(true)
                    } label: {
                        Image(systemName: "line.3.horizontal")
                    }.keyboardShortcut("[", modifiers: .command)
                        .accessibilityLabel("会话侧栏").accessibilityIdentifier("sessionSidebar")
                        .accessibilityValue(model.accountSignedIn
                            ? "已登录；电脑：\(model.hosts.count)；已连接：\(model.clients.values.filter { $0.ready }.count)；状态：\(model.error ?? model.accountError ?? "正常")"
                            : "未登录")
                }
            }
            .navigationTitle("miao")
            .navigationBarTitleDisplayMode(.inline)
        }
        .id((hostID?.uuidString ?? "no-host") + ":" + String(model.connectionEpoch))
    }

    @ViewBuilder private func sessionContent(_ client: HostClient) -> some View {
        if let session = activeSession(client) {
            SessionView(client: client, session: session, onClosed: { sessionID = nil })
            .id(session.summary.id)
        } else {
            ContentUnavailableView {
                Label("选择一个会话", systemImage: "sidebar.left")
            } description: {
                Text("点左上角打开侧栏，查看这台电脑上的会话。")
            }
        }
    }

    private func activeSession(_ client: HostClient) -> RemoteSession? {
        guard let sessionID else { return nil }
        if let cached = client.sessions[sessionID] { return cached }
        guard let summary = findSummary(client, id: sessionID) else { return nil }
        return client.session(summary)
    }

    /// A scene-restored id can outlive its Session (deleted on the computer,
    /// archived away, or on another page). Fall back only after a list exists.
    private func ensureSelection(_ client: HostClient) {
        if let sessionID, client.sessions[sessionID] != nil || findSummary(client, id: sessionID) != nil {
            return
        }
        guard let first = client.lists.values.flatMap({ $0 }).first else { return }
        sessionID = first.id
    }

    private func findSummary(_ client: HostClient, id: String) -> SessionSummary? {
        for (_, list) in client.lists {
            if let match = list.first(where: { $0.id == id }) { return match }
        }
        return nil
    }

    private func sessionCount(_ client: HostClient) -> Int {
        client.lists.values.reduce(0) { $0 + $1.count }
    }

    private var sidebarPanel: some View {
        Group {
            if let hostID, let client = model.clients[hostID] {
                sidebarContent(client)
            } else {
                emptySidebar
            }
        }
        .frame(maxWidth: 330)
        .frame(maxHeight: .infinity)
        .background(drawerSurface, ignoresSafeAreaEdges: [.top, .bottom, .leading])
        .overlay(alignment: .trailing) {
            Rectangle()
                .fill(Color.primary.opacity(0.08))
                .frame(width: 0.5)
                .ignoresSafeArea(edges: [.top, .bottom])
        }
        .shadow(color: .black.opacity(0.14), radius: 24, x: 8, y: 0)
    }

    @ViewBuilder private func sidebarContent(_ client: HostClient) -> some View {
        List {
            Section {
                HStack {
                    Text("电脑与会话").font(.headline)
                    Spacer()
                    Button { settingsPresented = true } label: {
                        Image(systemName: "gearshape")
                    }.accessibilityLabel("设置").accessibilityIdentifier("sidebarSettings").buttonStyle(.plain)
                    Button { setSidebar(false) } label: {
                        Image(systemName: "xmark")
                    }.accessibilityLabel("关闭侧栏").buttonStyle(.plain)
                }
            }
            ForEach(model.hosts) { record in
                if let host = model.clients[record.id] {
                    Section { sidebarHeader(host) }
                    accountSessionSections(host)
                }
            }
            if !pendingOperations(client).isEmpty {
                Section("待核对操作") {
                    ForEach(pendingOperations(client)) { operation in
                        VStack(alignment: .leading) {
                            Text(operation.kind.rawValue)
                            Text("结果尚未确认；不会自动重新发送").font(.caption).foregroundStyle(.secondary)
                        }
                    }
                    Button("核对操作结果") { Task { await client.reconcileOperations() } }.disabled(!client.ready)
                }
            }
            Section { sidebarActions(client) }
        }
        .listStyle(.insetGrouped)
        .scrollContentBackground(.hidden)
        .onAppear {
            Task { await client.refreshLists() }
            Task { await client.loadInbox() }
            Task { await model.refreshBadge() }
        }
        .refreshable {
            await client.refreshLists()
            await client.loadInbox()
            await model.refreshBadge()
        }
        .searchable(text: $search, prompt: "搜索会话")
        .task(id: search) {
            guard !search.isEmpty else { return }
            try? await Task.sleep(for: .milliseconds(300))
            guard !Task.isCancelled else { return }
            await client.refreshLists(search: search)
        }
        .confirmationDialog(
            deleteTarget.map { target in
                target.projectID == "mtty"
                    ? "关闭电脑端终端页面「\(target.title)」？"
                    : "永久删除「\(target.title)」？"
            } ?? "永久删除会话？",
            isPresented: Binding(get: { deleteTarget != nil }, set: { if !$0 { deleteTarget = nil } }),
            titleVisibility: .visible
        ) {
            Button(deleteTarget?.projectID == "mtty" ? "关闭页面" : "永久删除", role: .destructive) {
                guard let session = deleteTarget else { return }
                deleteTarget = nil
                Task {
                    let ok = await client.session(session).command(.sessionRemove, kind: .sessionRemove, payload: .object([:]))
                    if ok, sessionID == session.id {
                        sessionID = nil
                    }
                    await client.refreshLists()
                    await client.loadInbox()
                }
            }
            Button("取消", role: .cancel) { deleteTarget = nil }
        } message: {
            if deleteTarget?.projectID == "mtty" {
                Text("将关闭电脑 mtty 中对应的终端标签页，页面内正在运行的进程也会停止。")
            } else {
                Text("会话记录会从电脑上删除，无法撤销。")
            }
        }
    }

    private func displayHostLabel(_ client: HostClient) -> String {
        let raw = client.record.host.label
        let lower = raw.lowercased()
        let alreadyTagged = lower.contains("(mtty)") || lower.contains("（mtty）")
            || lower.contains("(desktop)") || lower.contains("（desktop）")
        if alreadyTagged { return raw }
        let isMtty = client.projects.contains { $0["id"]?.string == "mtty" }
            || client.lists.values.contains { $0.contains { $0.projectID == "mtty" } }
        return isMtty ? "\(raw) (mtty)" : raw
    }

    @ViewBuilder private func sidebarHeader(_ client: HostClient) -> some View {
        let hostTitle = displayHostLabel(client)
        HStack {
            Text(hostTitle).font(.headline)
            Spacer()
            Button {
                hostToForget = client.record
                forgetConfirmation = true
            } label: {
                Image(systemName: "xmark")
            }.accessibilityLabel("移除电脑：\(hostTitle)")
                .accessibilityIdentifier("removeHost-\(client.record.id.uuidString)").buttonStyle(.plain)
        }
        Label(client.connectionDescription, systemImage: client.ready ? "checkmark.circle.fill" : "network")
            .font(.footnote).foregroundStyle(client.ready ? Color.green : Color.secondary)
        if let error = client.error { Text(error).font(.footnote).foregroundStyle(.red) }
    }

    @ViewBuilder private func sessionSections(_ client: HostClient) -> some View {
        ForEach(client.lists.keys.sorted(), id: \.self) { project in
            sessionSection(client, project: project)
        }
    }

    @ViewBuilder private func accountSessionSections(_ client: HostClient) -> some View {
        if !client.inbox.isEmpty {
            Section("待处理 · \(client.inbox.count) 个会话 · \(client.totalPending) 项") {
                ForEach(client.inbox) { entry in
                    Button {
                        hostID = client.record.id
                        open(entry, client: client)
                    } label: {
                        VStack(alignment: .leading, spacing: 2) {
                            Text(entry.title)
                            Text(entry.summary).font(.caption).foregroundStyle(.secondary).lineLimit(1)
                        }
                    }
                    .buttonStyle(.plain)
                    .accessibilityIdentifier("inbox-\(entry.sessionID)")
                }
            }
        }
        let desktopHost = isDesktopHost(client)
        let allSessions = combinedSessions(client)
        let openSessions = desktopHost
            ? allSessions.filter { !$0.archived && $0.projectID != "mtty" }
            : allSessions.filter { isSessionOpen(client, session: $0) }
        if !openSessions.isEmpty {
            Section {
                ForEach(openSessions) { session in
                    sessionRow(client, session: session, project: nil, open: true)
                }
            } header: {
                Text(desktopHost ? "桌面会话 · \(openSessions.count)" : "已打开 · \(openSessions.count)")
            } footer: {
                if !desktopHost {
                    Text("历史会话可在终端输入 /resume 恢复")
                }
            }
        } else if client.ready {
            Section {
                Text(desktopHost ? "暂无桌面会话，点右上角 + 可新建" : "暂无打开的页面，可在终端输入 /resume 恢复会话")
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }
        }
    }

    private func combinedSessions(_ client: HostClient) -> [SessionSummary] {
        var seen = Set<String>()
        var result: [SessionSummary] = []
        for project in client.lists.keys.sorted() {
            for session in visible(client, project) where seen.insert(session.id).inserted {
                result.append(session)
            }
        }
        return result
    }

    private func isDesktopHost(_ client: HostClient) -> Bool {
        let lower = client.record.host.label.lowercased()
        if lower.contains("(desktop)") || lower.contains("（desktop）") {
            return true
        }
        guard client.ready else { return false }
        let hasMtty = client.projects.contains { $0["id"]?.string == "mtty" }
            || client.lists.values.contains { $0.contains { $0.projectID == "mtty" } }
        return !hasMtty
    }

    private func isSessionOpen(_ client: HostClient, session: SessionSummary) -> Bool {
        if session.active { return true }
        return client.sessions[session.id]?.pending["execution"]?["type"]?.string == "running"
    }

    private func sessionSection(_ client: HostClient, project: String) -> some View {
        Section(projectName(project)) {
            ForEach(visible(client, project)) { session in
                sessionRow(client, session: session, project: project, open: isSessionOpen(client, session: session))
            }
        }
    }

    private func sessionRow(_ client: HostClient, session: SessionSummary, project: String?, open: Bool = false) -> some View {
        let active = sessionID == session.id
        let pending = client.pendingCount(session.id)
        let muted = model.isMuted(session.id)
        let liveRunning = client.sessions[session.id]?.pending["execution"]?["type"]?.string == "running"
        let isTerminal = session.projectID == "mtty"
        return Button {
            hostID = client.record.id
            select(session)
        } label: {
            HStack(spacing: 10) {
                Image(systemName: isTerminal ? "terminal" : "bubble.left.and.text.bubble.right")
                    .foregroundStyle(active ? Color.accentColor : (open ? Color.green : Color.secondary))
                VStack(alignment: .leading, spacing: 2) {
                    HStack(spacing: 4) {
                        if session.pinned {
                            Image(systemName: "pin.fill").font(.caption2).foregroundStyle(.orange)
                        }
                        Text(session.title)
                            .font(active ? Font.body.weight(.semibold) : Font.body)
                            .lineLimit(2)
                    }
                    HStack(spacing: 6) {
                        if let updated = session.updated {
                            Text(updated, format: .relative(presentation: .named))
                        }
                        if session.archived { Text("已归档") }
                    }
                    .font(.caption2).foregroundStyle(.secondary)
                }
                Spacer(minLength: 4)
                if liveRunning {
                    ProgressView().controlSize(.mini)
                        .accessibilityLabel("正在执行")
                }
                if muted {
                    Image(systemName: "bell.slash")
                        .font(.caption2)
                        .foregroundStyle(.secondary)
                        .accessibilityLabel("已静音此会话的待办提醒")
                } else if pending > 0 {
                    Text("\(pending)")
                        .font(.caption2.weight(.bold))
                        .foregroundStyle(.orange)
                        .padding(.horizontal, 6).padding(.vertical, 2)
                        .background(Color.orange.opacity(0.16), in: Capsule())
                        .accessibilityLabel("\(pending) 项待处理")
                }
                if active {
                    Image(systemName: "checkmark").font(.caption.weight(.semibold)).foregroundStyle(Color.accentColor)
                }
            }.contentShape(Rectangle())
        }.buttonStyle(.plain)
            .contextMenu {
                Button {
                    Task { await model.toggleMute(session.id) }
                } label: {
                    Label(muted ? "取消静音待办" : "静音待办（仅本机）",
                          systemImage: muted ? "bell" : "bell.slash")
                }
                if client.record.grant.permissions.contains(.sessionRename) {
                    Button {
                        Task { await setPinned(client, session, !session.pinned) }
                    } label: {
                        Label(session.pinned ? "取消置顶" : "置顶",
                              systemImage: session.pinned ? "pin.slash" : "pin")
                    }
                    Button {
                        Task { await setArchived(client, session, !session.archived) }
                    } label: {
                        Label(session.archived ? "取消归档" : "归档",
                              systemImage: session.archived ? "archivebox" : "archivebox.fill")
                    }
                }
                if client.record.grant.permissions.contains(.sessionDelete) {
                    Button(role: .destructive) { deleteTarget = session } label: {
                        Label(
                            isTerminal ? "关闭电脑端终端页面" : "永久删除",
                            systemImage: isTerminal ? "xmark.square" : "trash"
                        )
                    }
                }
            }
            .swipeActions(edge: .leading, allowsFullSwipe: false) {
                if client.record.grant.permissions.contains(.sessionRename) {
                    Button {
                        Task { await setPinned(client, session, !session.pinned) }
                    } label: {
                        Label(session.pinned ? "取消置顶" : "置顶",
                              systemImage: session.pinned ? "pin.slash" : "pin")
                    }.tint(.blue)
                }
            }
            .swipeActions(edge: .trailing, allowsFullSwipe: false) {
                if client.record.grant.permissions.contains(.sessionDelete) {
                    Button(role: .destructive) { deleteTarget = session } label: {
                        Label(isTerminal ? "关闭" : "删除", systemImage: isTerminal ? "xmark.square" : "trash")
                    }
                }
                if client.record.grant.permissions.contains(.sessionRename) {
                    Button {
                        Task { await setArchived(client, session, !session.archived) }
                    } label: {
                        Label(session.archived ? "取消归档" : "归档",
                              systemImage: session.archived ? "archivebox" : "archivebox.fill")
                    }.tint(.orange)
                }
            }
            .onAppear {
                guard search.isEmpty, let project,
                      session.id == visible(client, project).last?.id else { return }
                Task { await loadMore(client, project) }
            }
    }

    private func loadMore(_ client: HostClient, _ project: String) async {
        guard client.next[project] != nil, !client.loadingMore.contains(project) else { return }
        client.loadingMore.insert(project)
        defer { client.loadingMore.remove(project) }
        await client.refreshLists(more: project)
    }

    @ViewBuilder private func sidebarActions(_ client: HostClient) -> some View {
        if client.record.grant.permissions.contains(.sessionCreate) {
            Button { creating = true } label: {
                Label("新会话", systemImage: "plus").frame(maxWidth: .infinity, alignment: .leading)
            }.keyboardShortcut("n", modifiers: .command)
                .disabled(!client.ready)
        }
        Button { Task { await client.refreshLists() } } label: {
            Label("刷新会话", systemImage: "arrow.clockwise").frame(maxWidth: .infinity, alignment: .leading)
        }.disabled(!client.ready)
        // Always reachable: without the permission the screen explains which
        // authorization step is missing instead of hiding the feature.
        Button { providersHost = client.record.id } label: {
            Label("服务商与模型", systemImage: "key.horizontal").frame(maxWidth: .infinity, alignment: .leading)
        }
        .disabled(!client.ready)
        .accessibilityIdentifier("providersSettings")
        Button { accountPresented = true } label: {
            Label(model.accountSignedIn ? "中继账号" : "登录中继", systemImage: "person.crop.circle")
                .frame(maxWidth: .infinity, alignment: .leading)
        }.accessibilityIdentifier("hubAccount")
        Button { pairing = true } label: {
            Label("连接电脑", systemImage: "qrcode.viewfinder").frame(maxWidth: .infinity, alignment: .leading)
        }
        Button(role: .destructive) { hostToForget = client.record; forgetConfirmation = true } label: {
            Label("从这台设备移除", systemImage: "trash").frame(maxWidth: .infinity, alignment: .leading)
        }
    }

    private func pendingOperations(_ client: HostClient) -> [PendingOperation] {
        client.operations.filter { [.prepared, .awaitingConfirmation, .outcomeUnknown].contains($0.status) }
    }

    private func select(_ session: SessionSummary) {
        sessionID = session.id
        setSidebar(false)
    }

    /// Opens a Session straight from the inbox: set the target first, then let the
    /// list catch up, because the entry may sit on a page that is not loaded yet.
    private func open(_ entry: InboxEntry, client: HostClient) {
        sessionID = entry.sessionID
        setSidebar(false)
        Task { await client.refreshLists() }
    }

    /// Archived Sessions stay out of the way until the owner asks to see them.
    private func visible(_ client: HostClient, _ project: String) -> [SessionSummary] {
        (client.lists[project] ?? []).filter { showArchived || !$0.archived }
    }

    private func setPinned(_ client: HostClient, _ session: SessionSummary, _ pinned: Bool) async {
        _ = await client.session(session).command(.sessionPin, kind: .sessionPin,
                                                  payload: .object(["pinned": .bool(pinned)]))
        await client.refreshLists()
    }

    private func setArchived(_ client: HostClient, _ session: SessionSummary, _ archived: Bool) async {
        _ = await client.session(session).command(.sessionArchive, kind: .sessionArchive,
                                                  payload: .object(["archived": .bool(archived)]))
        await client.refreshLists()
    }

    private var emptySidebar: some View {
        List {
            Section {
                HStack(spacing: 6) {
                    MiaoCatMarkView(size: 26)
                    Text("miao").font(.headline)
                    Spacer()
                    Button { settingsPresented = true } label: {
                        Image(systemName: "gearshape")
                    }.accessibilityLabel("设置").accessibilityIdentifier("sidebarSettings").buttonStyle(.plain)
                    Button { setSidebar(false) } label: {
                        Image(systemName: "xmark")
                    }.accessibilityLabel("关闭侧栏").buttonStyle(.plain)
                }
                Button { accountPresented = true } label: {
                    Label(model.accountSignedIn ? "中继账号" : "登录中继", systemImage: "person.crop.circle")
                        .frame(maxWidth: .infinity, alignment: .leading)
                }.accessibilityIdentifier("hubAccount")
                Button { pairing = true } label: {
                    Label("连接电脑", systemImage: "qrcode.viewfinder").frame(maxWidth: .infinity, alignment: .leading)
                }
                if let error = model.error { Text(error).foregroundStyle(.red).font(.footnote) }
                if let error = model.accountError { Text(error).foregroundStyle(.red).font(.footnote) }
            } header: { Text("我的电脑") } footer: {
                Text("在电脑上打开 /remote-control 并登录同一账号，或扫描配对码。")
            }
        }
        .listStyle(.insetGrouped)
        .navigationTitle("miao")
        .navigationBarTitleDisplayMode(.inline)
        .toolbar {
            ToolbarItem(placement: .topBarTrailing) {
                Button { setSidebar(false) } label: { Image(systemName: "xmark") }
            }
        }
    }

    private func projectName(_ id: String) -> String {
        if id.isEmpty { return "已授权会话" }
        guard let hostID, let client = model.clients[hostID] else { return "项目" }
        return client.projects.first(where: { $0["id"]?.string == id })?["name"]?.string ?? "项目"
    }

    private func applyNotification() {
        guard phase == .active else { return }
        if let target = model.notificationHostID {
            model.notificationHostID = nil
            hostID = target
        }
        if let destination = model.notificationDestination {
            model.notificationDestination = nil
            hostID = destination.hostID
            notificationSession = destination
        }
    }

    /// A notification can arrive before the host registry has loaded. Keep the
    /// target until the matching host appears instead of dropping the request.
    private func consumeDeepLink() {
        guard let target = pendingDeepLink,
              let record = model.hosts.first(where: { $0.host.target.hostID == target.hostID })
        else { return }
        hostID = record.id
        sessionID = target.sessionID
        pendingDeepLink = nil
        setSidebar(false)
    }

    @MainActor private func attach() async {
        attachEpoch += 1
        let generation = attachEpoch
        let target = hostID
        let previous = attached
        attached = target
        if let previous, previous != target { await model.clients[previous]?.removeScene(sceneID) }
        guard attachEpoch == generation else { return }
        // The environment phase inside a task is the value captured when the
        // task started, which on a cold launch can still be `.inactive` at the
        // moment the async work resumes. Registering that stale value leaves the
        // host at "等待连接" until the next background/foreground cycle, so read
        // the live application state instead.
        let current = liveScenePhase
        model.scene(sceneID, phase: current)
        if let target { await model.clients[target]?.scene(sceneID, phase: current) }
    }

    private var liveScenePhase: ScenePhase {
        switch UIApplication.shared.applicationState {
        case .active: return .active
        case .inactive: return .inactive
        case .background: return .background
        @unknown default: return .background
        }
    }
}

struct DeepLinkTarget: Equatable {
    let hostID: String
    let sessionID: String

    init?(url: URL) {
        guard url.scheme?.lowercased() == "miao", url.host?.lowercased() == "session" else { return nil }
        let parts = url.pathComponents.filter { $0 != "/" }
        guard parts.count >= 2 else { return nil }
        hostID = parts[0]
        sessionID = parts[1]
    }
}

struct ComposerAttachment: Identifiable, Equatable, Sendable {
    let id: UUID
    let name: String
    let mimeType: String
    let data: Data
    let fileURL: URL?
    let byteSize: Int64
    let thumbnailData: Data?
    let isTemporaryFile: Bool

    init(
        id: UUID = UUID(),
        name: String,
        mimeType: String,
        data: Data = Data(),
        fileURL: URL? = nil,
        byteSize: Int64? = nil,
        thumbnailData: Data? = nil,
        isTemporaryFile: Bool = false
    ) {
        self.id = id
        self.name = name
        self.mimeType = mimeType
        self.data = data
        self.fileURL = fileURL
        self.byteSize = byteSize ?? Int64(data.count)
        self.thumbnailData = thumbnailData
        self.isTemporaryFile = isTemporaryFile
    }

    var isVideo: Bool { mimeType.hasPrefix("video/") }
    var image: UIImage? {
        if !data.isEmpty, let image = UIImage(data: data) { return image }
        if let thumbnailData, !thumbnailData.isEmpty, let image = UIImage(data: thumbnailData) { return image }
        return nil
    }
}

struct PickedMovie: Transferable, Sendable {
    let url: URL
    let originalFilename: String

    static var transferRepresentation: some TransferRepresentation {
        FileRepresentation(importedContentType: .movie) { received in
            try Self.copyReceivedFile(received.file)
        }
        FileRepresentation(importedContentType: .video) { received in
            try Self.copyReceivedFile(received.file)
        }
    }

    private static func copyReceivedFile(_ sourceURL: URL) throws -> Self {
        let caches = FileManager.default.urls(for: .cachesDirectory, in: .userDomainMask)[0]
        let dir = caches.appendingPathComponent("PickedMedia", isDirectory: true)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        Self.sweepStaleFiles(in: dir)
        let ext = sourceURL.pathExtension.isEmpty ? "mov" : sourceURL.pathExtension.lowercased()
        let destination = dir.appendingPathComponent("\(UUID().uuidString).\(ext)")
        if FileManager.default.fileExists(atPath: destination.path) {
            try FileManager.default.removeItem(at: destination)
        }
        try FileManager.default.copyItem(at: sourceURL, to: destination)
        return Self(url: destination, originalFilename: sourceURL.lastPathComponent)
    }

    private static func sweepStaleFiles(in dir: URL) {
        let cutoff = Date().addingTimeInterval(-24 * 60 * 60)
        guard let entries = try? FileManager.default.contentsOfDirectory(
            at: dir,
            includingPropertiesForKeys: [.contentModificationDateKey]
        ) else { return }
        for entry in entries {
            let modified = (try? entry.resourceValues(forKeys: [.contentModificationDateKey]).contentModificationDate) ?? .distantPast
            if modified < cutoff {
                try? FileManager.default.removeItem(at: entry)
            }
        }
    }
}

@MainActor
struct PairingView: View {
    @Bindable var model: AppModel
    @Binding var initialURI: String
    @Environment(\.dismiss) private var dismiss
    @State private var uri = ""
    @State private var label = UIDevice.current.userInterfaceIdiom == .pad ? "我的 iPad" : "我的 iPhone"
    @State private var scanning = false
    @State private var previousHosts = Set<UUID>()

    var body: some View {
        NavigationStack {
            Form {
                Section("设备名称") { TextField("这台设备的名称", text: $label).textContentType(.nickname) }
                Section {
                    Button("扫描电脑上的二维码", systemImage: "qrcode.viewfinder") { scanning = true }
                    TextField("粘贴 miao 配对链接", text: $uri, axis: .vertical)
                        .lineLimit(1...4)
                        .textInputAutocapitalization(.never).autocorrectionDisabled().privacySensitive()
                        .accessibilityIdentifier("pairingURI")
                    Button("开始配对") { model.pair(uri.trimmingCharacters(in: .whitespacesAndNewlines), label: label); uri = "" }
                        .disabled(model.pairing != nil || uri.isEmpty || label.isEmpty || label.utf16.count > 128)
                } header: { Text("连接电脑") } footer: { Text("链接只用于一次配对。请核对电脑和手机显示的设备指纹，再在电脑上批准。") }
                if let progress = model.pairing {
                    Section { ProgressView(progress); if let fingerprint = model.fingerprint {
                        Text(fingerprint).font(.system(.footnote, design: .monospaced)).textSelection(.enabled)
                    }; Button("取消配对", role: .cancel) { model.cancelPairing() } }
                }
                if let error = model.error { Section { Text(error).foregroundStyle(.red) } }
            }
            .navigationTitle("连接电脑")
            .toolbar { ToolbarItem(placement: .cancellationAction) { Button("关闭") { model.cancelPairing(); dismiss() } } }
            .onAppear { uri = initialURI; previousHosts = Set(model.hosts.map(\.id)) }
            .onChange(of: model.hosts.map(\.id)) { _, ids in
                if ids.contains(where: { !previousHosts.contains($0) }) { dismiss() }
            }
            .sheet(isPresented: $scanning) {
                ScannerView(scanned: { value in uri = value; scanning = false }, manual: { scanning = false })
            }
        }
    }
}

@MainActor
struct CreateSessionView: View {
    @Bindable var client: HostClient
    var onCreated: (String) -> Void
    @Environment(\.dismiss) private var dismiss
    @State private var history: [String] = [""]
    @State private var historyIndex = 0
    @State private var currentName = ""
    @State private var entries: [BrowseEntry] = []
    @State private var loading = false
    @State private var loadError: String?
    @State private var loadEpoch = 0
    @State private var query = ""
    @State private var creating = false
    @State private var createError: String?

    private struct BrowseEntry: Identifiable, Equatable, Sendable {
        let name: String
        let path: String
        let kind: String
        let childCount: Int?
        var id: String { path }
    }

    private var currentPath: String {
        guard history.indices.contains(historyIndex) else { return "" }
        return history[historyIndex]
    }

    private var canGoBack: Bool { historyIndex > 0 }
    private var canGoForward: Bool { historyIndex + 1 < history.count }
    private var supportsFileBrowse: Bool { client.capabilities.supports("fsBrowse") }

    private var headerTitle: String {
        if currentPath.isEmpty {
            let label = client.record.host.label.trimmingCharacters(in: .whitespacesAndNewlines)
            return label.isEmpty ? "我的电脑" : label
        }
        return currentName.isEmpty ? currentPath : currentName
    }

    private var filteredEntries: [BrowseEntry] {
        let trimmed = query.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return entries }
        return entries.filter {
            $0.name.localizedCaseInsensitiveContains(trimmed) || $0.path.localizedCaseInsensitiveContains(trimmed)
        }
    }

    private let gridColumns = [
        GridItem(.flexible(), spacing: 14),
        GridItem(.flexible(), spacing: 14),
        GridItem(.flexible(), spacing: 14),
    ]

    var body: some View {
        VStack(spacing: 0) {
            filesTopBar
            filesSearchBar
            if !supportsFileBrowse {
                legacyHostBanner
            }
            if !currentPath.isEmpty {
                currentPathBar
            }
            if let createError {
                Text(createError)
                    .font(.caption)
                    .foregroundStyle(.red)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(.horizontal, 18)
                    .padding(.bottom, 6)
            }
            filesGridContent
        }
        .background(Color(uiColor: .systemBackground))
        .task {
            await loadDirectory("")
        }
    }

    private var filesTopBar: some View {
        HStack(spacing: 10) {
            HStack(spacing: 0) {
                Button {
                    guard canGoBack else { return }
                    UIImpactFeedbackGenerator(style: .light).impactOccurred()
                    historyIndex -= 1
                    query = ""
                    entries = []
                    createError = nil
                    loadError = nil
                    Task { await loadDirectory(currentPath) }
                } label: {
                    Image(systemName: "chevron.left")
                        .font(.system(size: 16, weight: .semibold))
                        .foregroundStyle(canGoBack ? Color.primary : Color.secondary.opacity(0.35))
                        .frame(width: 38, height: 34)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .disabled(!canGoBack || loading)
                .accessibilityLabel("返回上一级")

                Divider()
                    .frame(height: 16)
                    .opacity(0.3)

                Button {
                    guard canGoForward else { return }
                    UIImpactFeedbackGenerator(style: .light).impactOccurred()
                    historyIndex += 1
                    query = ""
                    entries = []
                    createError = nil
                    loadError = nil
                    Task { await loadDirectory(currentPath) }
                } label: {
                    Image(systemName: "chevron.right")
                        .font(.system(size: 16, weight: .semibold))
                        .foregroundStyle(canGoForward ? Color.primary : Color.secondary.opacity(0.35))
                        .frame(width: 38, height: 34)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .disabled(!canGoForward || loading)
                .accessibilityLabel("前进到下一级")
            }
            .background(Color.primary.opacity(0.08), in: Capsule())
            .overlay(Capsule().strokeBorder(Color.primary.opacity(0.08), lineWidth: 0.75))

            Spacer(minLength: 6)

            Text(headerTitle)
                .font(.headline)
                .lineLimit(1)
                .truncationMode(.middle)

            Spacer(minLength: 6)

            HStack(spacing: 8) {
                Button {
                    createTerminal(in: currentPath)
                } label: {
                    if creating {
                        ProgressView()
                            .controlSize(.small)
                            .tint(.white)
                            .frame(width: 48, height: 32)
                            .background(Color.accentColor, in: Capsule())
                    } else {
                        Text("确定")
                            .font(.subheadline.weight(.semibold))
                            .foregroundStyle(.white)
                            .padding(.horizontal, 14)
                            .frame(height: 32)
                            .background(client.ready ? Color.accentColor : Color.secondary.opacity(0.35), in: Capsule())
                    }
                }
                .buttonStyle(.plain)
                .disabled(creating || !client.ready)
                .accessibilityIdentifier("confirmDirectory")

                Button { dismiss() } label: {
                    Image(systemName: "xmark")
                        .font(.system(size: 13, weight: .semibold))
                        .foregroundStyle(.secondary)
                        .frame(width: 32, height: 32)
                        .background(Color.primary.opacity(0.08), in: Circle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel("关闭")
            }
        }
        .padding(.horizontal, 16)
        .padding(.top, 14)
        .padding(.bottom, 10)
    }

    private var filesSearchBar: some View {
        HStack(spacing: 8) {
            Image(systemName: "magnifyingglass")
                .font(.subheadline)
                .foregroundStyle(.secondary)
            TextField("搜索", text: $query)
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
        .padding(.horizontal, 12)
        .padding(.vertical, 9)
        .background(Color.primary.opacity(0.07), in: Capsule())
        .padding(.horizontal, 16)
        .padding(.bottom, 10)
    }

    private var legacyHostBanner: some View {
        HStack(alignment: .top, spacing: 8) {
            Image(systemName: "exclamationmark.triangle.fill")
                .font(.caption)
                .foregroundStyle(.orange)
                .padding(.top, 1)
            Text("此电脑端 miao-remote 尚未更新，暂不支持浏览全部盘符和子目录；更新电脑端后即可浏览，当前可点选已知目录后点「确定」。")
                .font(.caption)
                .foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
            Spacer(minLength: 0)
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 8)
        .background(Color.orange.opacity(0.10), in: RoundedRectangle(cornerRadius: 10, style: .continuous))
        .padding(.horizontal, 16)
        .padding(.bottom, 8)
    }

    private var currentPathBar: some View {
        HStack(spacing: 6) {
            Image(systemName: "folder")
                .font(.caption2)
                .foregroundStyle(.secondary)
            Text(currentPath)
                .font(.caption.monospaced())
                .foregroundStyle(.secondary)
                .lineLimit(1)
                .truncationMode(.middle)
            Spacer(minLength: 4)
        }
        .padding(.horizontal, 18)
        .padding(.bottom, 8)
    }

    @ViewBuilder
    private var filesGridContent: some View {
        if loading && entries.isEmpty {
            VStack(spacing: 12) {
                ProgressView()
                Text("正在读取电脑目录…")
                    .font(.footnote)
                    .foregroundStyle(.secondary)
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        } else if let loadError, entries.isEmpty {
            VStack(spacing: 12) {
                Image(systemName: "folder.badge.questionmark")
                    .font(.largeTitle)
                    .foregroundStyle(.secondary)
                Text(loadError)
                    .font(.footnote)
                    .foregroundStyle(.secondary)
                    .multilineTextAlignment(.center)
                    .padding(.horizontal, 24)
                Button("重试") {
                    Task { await loadDirectory(currentPath) }
                }
                .buttonStyle(.bordered)
                .controlSize(.small)
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        } else if filteredEntries.isEmpty {
            VStack(spacing: 10) {
                Image(systemName: "folder")
                    .font(.system(size: 40))
                    .foregroundStyle(.secondary.opacity(0.5))
                Text(query.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
                     ? (supportsFileBrowse ? "暂无子文件夹" : "电脑端暂不支持浏览子文件夹")
                     : "没有匹配的文件夹")
                    .font(.subheadline)
                    .foregroundStyle(.secondary)
                Text("点击右上角「确定」即可在当前目录打开终端")
                    .font(.caption)
                    .foregroundStyle(.tertiary)
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        } else {
            ScrollView {
                LazyVGrid(columns: gridColumns, spacing: 22) {
                    ForEach(filteredEntries) { item in
                        Button {
                            navigate(to: item)
                        } label: {
                            folderTile(item)
                        }
                        .buttonStyle(.plain)
                    }
                }
                .padding(.horizontal, 16)
                .padding(.top, 8)
                .padding(.bottom, 24)
            }
            .id(currentPath)
        }
    }

    private func folderTile(_ item: BrowseEntry) -> some View {
        VStack(spacing: 6) {
            ZStack {
                if item.kind == "drive" {
                    Image(systemName: "internaldrive.fill")
                        .font(.system(size: 44))
                        .foregroundStyle(
                            LinearGradient(
                                colors: [Color.cyan, Color.blue],
                                startPoint: .top,
                                endPoint: .bottom
                            )
                        )
                } else if item.kind == "home" {
                    Image(systemName: "folder.fill")
                        .font(.system(size: 48))
                        .foregroundStyle(
                            LinearGradient(
                                colors: [Color(red: 0.36, green: 0.78, blue: 0.99), Color(red: 0.16, green: 0.56, blue: 0.96)],
                                startPoint: .top,
                                endPoint: .bottom
                            )
                        )
                        .overlay(
                            Image(systemName: "house.fill")
                                .font(.system(size: 16, weight: .semibold))
                                .foregroundStyle(.white.opacity(0.9))
                                .offset(y: 4)
                        )
                } else {
                    Image(systemName: "folder.fill")
                        .font(.system(size: 48))
                        .foregroundStyle(
                            LinearGradient(
                                colors: [Color(red: 0.36, green: 0.78, blue: 0.99), Color(red: 0.16, green: 0.56, blue: 0.96)],
                                startPoint: .top,
                                endPoint: .bottom
                            )
                        )
                }
            }
            .frame(height: 54)

            Text(item.name)
                .font(.footnote.weight(.medium))
                .foregroundStyle(.primary)
                .lineLimit(2)
                .multilineTextAlignment(.center)

            if let count = item.childCount {
                Text("\(count) 项")
                    .font(.caption2)
                    .foregroundStyle(.secondary)
            }
        }
        .frame(maxWidth: .infinity)
        .contentShape(Rectangle())
    }

    private func navigate(to entry: BrowseEntry) {
        UIImpactFeedbackGenerator(style: .light).impactOccurred()
        if historyIndex + 1 < history.count {
            history.removeSubrange((historyIndex + 1)...)
        }
        history.append(entry.path)
        historyIndex = history.count - 1
        currentName = entry.name
        query = ""
        entries = []
        createError = nil
        loadError = nil
        Task { await loadDirectory(entry.path) }
    }

    private func loadDirectory(_ path: String) async {
        loadEpoch += 1
        let epoch = loadEpoch
        loading = true
        loadError = nil
        guard supportsFileBrowse else {
            if path.isEmpty {
                currentName = client.record.host.label
                let fallback = fallbackProjectEntries()
                entries = fallback
                if fallback.isEmpty {
                    loadError = "此电脑端 miao-remote 尚未更新，暂不支持浏览目录。"
                }
            } else {
                entries = []
                loadError = nil
            }
            loading = false
            return
        }
        do {
            let response = try await client.request(
                .fsList,
                operationID: UUID(),
                payload: .object(["path": .string(path)])
            )
            guard epoch == loadEpoch, currentPath == path else { return }
            if let name = response["name"]?.string, !name.isEmpty {
                currentName = name
            } else if path.isEmpty {
                currentName = client.record.host.label
            }
            entries = (response["entries"]?.array ?? []).compactMap { item in
                guard let name = item["name"]?.string,
                      let itemPath = item["path"]?.string,
                      !name.isEmpty, !itemPath.isEmpty else { return nil }
                let kind = item["kind"]?.string ?? "folder"
                let count = item["childCount"]?.number.map { Int($0) }
                return BrowseEntry(name: name, path: itemPath, kind: kind, childCount: count)
            }
        } catch {
            guard epoch == loadEpoch, currentPath == path else { return }
            entries = []
            switch error {
            case RemoteRPCError.rejected("forbidden"):
                loadError = "没有权限访问该目录，请检查电脑端授权或目录权限。"
            case RemoteRPCError.disconnected, RemoteRPCError.timeout:
                loadError = "与电脑连接已断开，请稍后重试。"
            default:
                loadError = path.isEmpty
                    ? "无法读取电脑目录，请确认电脑端 miao-remote 已更新后重试。"
                    : "无法打开该目录（可能无权限或已移动）。"
            }
        }
        if epoch == loadEpoch {
            loading = false
        }
    }

    private func fallbackProjectEntries() -> [BrowseEntry] {
        var result: [BrowseEntry] = []
        var seen = Set<String>()
        for project in client.projects {
            for directory in project["directories"]?.array ?? [] {
                guard let rawID = directory["id"]?.string else { continue }
                let trimmed = rawID.trimmingCharacters(in: .whitespacesAndNewlines)
                guard !trimmed.isEmpty, seen.insert(trimmed.lowercased()).inserted else { continue }
                let path = directory["path"]?.string ?? trimmed
                let name = directory["name"]?.string ?? trimmed
                let kind = path.count <= 3 && path.contains(":") ? "drive" : "folder"
                result.append(BrowseEntry(name: name, path: path, kind: kind, childCount: nil))
            }
        }
        return result
    }

    private func createTerminal(in directoryID: String) {
        creating = true
        createError = nil
        let labelLower = client.record.host.label.lowercased()
        let isDesktopHost = labelLower.contains("(desktop)") || labelLower.contains("（desktop）")
            || (client.ready
                && !client.projects.contains { $0["id"]?.string == "mtty" }
                && !client.lists.values.contains { $0.contains { $0.projectID == "mtty" } })
        let targetProjectID = isDesktopHost ? "default" : "mtty"
        let targetKind = isDesktopHost ? "miao" : "terminal"
        Task {
            do {
                let created = try await client.mutate(
                    .sessionCreate,
                    kind: .sessionCreate,
                    target: OperationTarget(
                        hostID: client.record.host.target.hostID,
                        runtimeID: client.runtimeID,
                        projectID: targetProjectID
                    ),
                    payload: .object([
                        "kind": .string(targetKind),
                        "directoryID": .string(directoryID),
                    ])
                )
                await client.refreshLists()
                if let id = created["data"]?["id"]?.string { onCreated(id) }
                dismiss()
            } catch RemoteRPCError.rejected(let code) where code == "mtty_pane_new_unavailable" {
                createError = "电脑端 mtty 暂不支持远程新建终端，请先更新电脑端 mtty 后重试。"
            } catch {
                createError = userMessage(error)
            }
            creating = false
        }
    }
}

@MainActor
struct SessionView: View {
    @Bindable var client: HostClient
    @Bindable var session: RemoteSession
    var showsSidebarToggle = false
    var onSidebar: (() -> Void)?
    var onNewSession: (() -> Void)? = nil
    var onClosed: (() -> Void)? = nil
    @State private var speech = SpeechInput()
    @State private var pickedPhotos: [PhotosPickerItem] = []
    @State private var photosPresented = false
    @State private var fileImporterPresented = false
    @State private var loadingMedia = false
    @State private var attachments: [ComposerAttachment] = []
    @State private var diffPresented = false
    @State private var renamePresented = false
    @State private var selectionPresented = false
    @State private var menuPresented = false
    @State private var selectedAction: String?
    @State private var closeConfirmMode: String?
    @State private var title = ""
    @State private var queue = false
    @State private var followsLatest = true
    @State private var isNearBottom = true
    @State private var bottomAnchorVisible = true
    @State private var userDragging = false
    @State private var hasOverflowBelow = false
    @State private var suppressUnpinUntil: Date = .distantPast
    @State private var streamingPinTask: Task<Void, Never>?
    @State private var lastStreamingPinAt: CFAbsoluteTime = 0
    @State private var didInitialPin = false
    @State private var autoLoadEarlierCooldownUntil: Date = .distantPast
    @State private var searchPresented = false
    @State private var jumpTarget: String?
    @State private var commandInspection: CommandInspectionState?
    @State private var selectionSummary: SessionSelectionSummary?
    @State private var selectionFetchedMessageCount = -1
    @State private var selectionRefreshTask: Task<Void, Never>?
    @State private var selectionRefreshPending = false
    @State private var activeQuestionSheet: QuestionPromptRequest?
    @State private var dismissedQuestionIDs = Set<String>()
    @State private var questionSubmitting = false
    @State private var questionSubmitted = false
    @State private var questionError: String?
    @State private var previewingFile: RemoteDownloadedFile?
    @State private var sessionViewVisible = true
    @State private var pinTask: Task<Void, Never>?
    @State private var selectingMessageText: String?
    @State private var inlineSelectingRowID: String?
    @State private var inlineSelectingTapPoint: CGPoint?
    @State private var copiedMessageID: String?
    private let bottomID = "session-bottom"
    /// Queueing is only meaningful while a turn is running.
    private var running: Bool { session.pending["execution"]?["type"]?.string == "running" }
    private var executionID: String? {
        guard running else { return nil }
        return session.pending["execution"]?["executionID"]?.string
    }
    private var pendingQuestions: [QuestionPromptRequest] {
        (session.pending["questions"]?.array ?? []).compactMap(QuestionPromptRequest.from)
    }
    private var activePendingQuestion: QuestionPromptRequest? {
        pendingQuestions.first
    }
    private var remoteQuestionSourceLabel: String {
        let hostLabel = client.record.host.label.trimmingCharacters(in: .whitespacesAndNewlines)
        if !hostLabel.isEmpty { return "来自电脑 · \(hostLabel)" }
        return "来自电脑"
    }
    private var permissionCount: Int {
        session.pending["permissions"]?.array?.count ?? 0
    }
    private var waitingCount: Int {
        permissionCount + pendingQuestions.count
    }
    @State private var notice: String?
    @FocusState private var composing: Bool
    @Environment(\.scenePhase) private var phase

    private struct IndexedMessageRow: Identifiable, Equatable {
        let id: String
        let index: Int
        let message: JSONValue
    }

    private struct RemoteTranscriptRow: Identifiable, Equatable {
        let id: String
        let messageKey: String
        let kind: Kind

        enum Kind: Equatable {
            case standard(row: IndexedMessageRow, showDivider: Bool, animateStreaming: Bool)
            case userChunk(chunk: String, position: BubbleSegmentPosition, fullText: String, showDivider: Bool)
            case assistantChunk(chunk: String, position: BubbleSegmentPosition, fullText: String)
            case assistantFooter(fullText: String, message: JSONValue)
        }

        var rowInsets: EdgeInsets {
            switch kind {
            case .standard:
                return EdgeInsets(top: 10, leading: 16, bottom: 10, trailing: 16)
            case .userChunk(_, let position, _, let showDivider):
                switch position {
                case .single:
                    return EdgeInsets(top: showDivider ? 12 : 10, leading: 16, bottom: 10, trailing: 16)
                case .top:
                    return EdgeInsets(top: showDivider ? 12 : 10, leading: 16, bottom: 0, trailing: 16)
                case .middle:
                    return EdgeInsets(top: 0, leading: 16, bottom: 0, trailing: 16)
                case .bottom:
                    return EdgeInsets(top: 0, leading: 16, bottom: 10, trailing: 16)
                }
            case .assistantChunk(_, let position, _):
                switch position {
                case .single:
                    return EdgeInsets(top: 10, leading: 16, bottom: 4, trailing: 16)
                case .top:
                    return EdgeInsets(top: 10, leading: 16, bottom: 0, trailing: 16)
                case .middle:
                    return EdgeInsets(top: 0, leading: 16, bottom: 0, trailing: 16)
                case .bottom:
                    return EdgeInsets(top: 0, leading: 16, bottom: 4, trailing: 16)
                }
            case .assistantFooter:
                return EdgeInsets(top: 2, leading: 16, bottom: 10, trailing: 16)
            }
        }
    }

    private static func flattenableAssistantText(_ message: JSONValue, animateStreaming: Bool) -> String? {
        guard !animateStreaming,
              message["type"]?.string == "assistant",
              !MessageView.isRunning(message),
              !message.messageID.hasPrefix("mtty_screen_"),
              (message["attachments"]?.array?.isEmpty ?? true),
              message["command"] == nil,
              message["output"] == nil,
              message["error"] == nil else {
            return nil
        }
        let parts = message["content"]?.array ?? []
        for part in parts {
            let type = part["type"]?.string ?? ""
            if part["id"]?.string == "screen" { return nil }
            if type == "tool", part["state"]?["status"]?.string == "error" { return nil }
        }
        var segments: [String] = []
        if let text = message["text"]?.string, !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            segments.append(text)
        }
        if let summary = message["summary"]?.string, !summary.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            segments.append(summary)
        }
        for part in parts {
            if part["type"]?.string == "text",
               let text = part["text"]?.string,
               !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                segments.append(text)
            }
        }
        let combined = segments.joined(separator: "\n\n")
        return combined.count > 600 ? combined : nil
    }

    private static func flattenableUserText(_ message: JSONValue) -> String? {
        guard message["type"]?.string == "user",
              (message["attachments"]?.array?.isEmpty ?? true) else {
            return nil
        }
        let raw: String
        if let direct = message["text"]?.string, !direct.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            raw = direct
        } else {
            raw = (message["content"]?.array ?? []).compactMap { $0["text"]?.string }.joined(separator: "\n")
        }
        guard raw.count > 650, extractSentAttachmentRefs(from: raw).isEmpty else {
            return nil
        }
        return raw
    }

    private func indexedRows(from messages: [JSONValue]) -> [IndexedMessageRow] {
        var seen: [String: Int] = [:]
        return messages.enumerated().map { index, message in
            let rawID = message.messageID
            let baseID = rawID.isEmpty ? "msg-idx-\(index)" : rawID
            let occurrence = seen[baseID, default: 0]
            seen[baseID] = occurrence + 1
            let uniqueID = occurrence == 0 ? baseID : "\(baseID)#\(occurrence)"
            return IndexedMessageRow(id: uniqueID, index: index, message: message)
        }
    }

    private func flattenedRemoteRows(from rows: [IndexedMessageRow]) -> [RemoteTranscriptRow] {
        var result: [RemoteTranscriptRow] = []
        result.reserveCapacity(rows.count * 2)
        for row in rows {
            let showDivider = row.index > 0 && row.message["type"]?.string == "user"
            let animateStreaming = session.streamingIDs.contains(row.message.messageID)
            if let longAssistant = Self.flattenableAssistantText(row.message, animateStreaming: animateStreaming) {
                let chunks = MarkdownChunkCache.shared.markdownChunks(for: longAssistant)
                if chunks.count > 1 {
                    for (chunkIdx, chunk) in chunks.enumerated() {
                        let position = BubbleSegmentPosition.position(at: chunkIdx, count: chunks.count)
                        result.append(RemoteTranscriptRow(
                            id: chunkIdx == 0 ? row.id : "\(row.id)#c\(chunkIdx)",
                            messageKey: row.id,
                            kind: .assistantChunk(chunk: chunk, position: position, fullText: longAssistant)
                        ))
                    }
                    result.append(RemoteTranscriptRow(
                        id: "\(row.id)#af",
                        messageKey: row.id,
                        kind: .assistantFooter(fullText: longAssistant, message: row.message)
                    ))
                    continue
                }
            }
            if let longUser = Self.flattenableUserText(row.message) {
                let chunks = MarkdownChunkCache.shared.plainTextChunks(for: longUser)
                if chunks.count > 1 {
                    for (chunkIdx, chunk) in chunks.enumerated() {
                        let position = BubbleSegmentPosition.position(at: chunkIdx, count: chunks.count)
                        result.append(RemoteTranscriptRow(
                            id: chunkIdx == 0 ? row.id : "\(row.id)#uc\(chunkIdx)",
                            messageKey: row.id,
                            kind: .userChunk(
                                chunk: chunk,
                                position: position,
                                fullText: longUser,
                                showDivider: showDivider && chunkIdx == 0
                            )
                        ))
                    }
                    continue
                }
            }
            result.append(RemoteTranscriptRow(
                id: row.id,
                messageKey: row.id,
                kind: .standard(row: row, showDivider: showDivider, animateStreaming: animateStreaming)
            ))
        }
        return result
    }

    private func loadEarlierPreservingAnchor(proxy: ScrollViewProxy, anchorID: String?, autoTriggered: Bool) async {
        guard session.hasEarlierHistory, !session.loadingEarlier, client.ready else { return }
        followsLatest = false
        let loaded = await session.loadEarlier()
        if !loaded && autoTriggered {
            autoLoadEarlierCooldownUntil = Date().addingTimeInterval(3)
            return
        }
        if loaded, let anchorID {
            try? await Task.sleep(for: .milliseconds(40))
            var transaction = Transaction()
            transaction.disablesAnimations = true
            withTransaction(transaction) {
                proxy.scrollTo(anchorID, anchor: .top)
            }
        }
    }

    var body: some View {
        let visibleMessages = session.displayed.filter(MessageView.isVisible)
        let trailingLiveMessage: JSONValue? = {
            guard let last = visibleMessages.last,
                  MessageView.isRunning(last),
                  !MessageView.hasFinalContent(last) else { return nil }
            return last
        }()
        let mainMessages = trailingLiveMessage == nil ? visibleMessages : Array(visibleMessages.dropLast())
        let mainRows = indexedRows(from: mainMessages)
        let transcriptRows = flattenedRemoteRows(from: mainRows)
        let hasLiveAssistantBubble = mainMessages.last.map { MessageView.isRunning($0) } ?? false
        let hasActiveOutgoingPrompt = session.outbox.contains { item in
            !item.queued && (item.status == .accepted || (item.status == .sending && item.detail == nil))
        }
        ScrollViewReader { proxy in
            List {
                if !visibleMessages.isEmpty && session.loading {
                    HStack(spacing: 6) {
                        ProgressView().controlSize(.mini)
                        Text("正在同步最新会话…")
                            .font(.caption)
                            .foregroundStyle(.secondary)
                    }
                    .frame(maxWidth: .infinity)
                    .listRowSeparator(.hidden)
                    .listRowBackground(Color.clear)
                    .listRowInsets(EdgeInsets(top: 8, leading: 16, bottom: 4, trailing: 16))
                }
                if session.loadingEarlier {
                    HStack(spacing: 6) {
                        ProgressView().controlSize(.mini)
                        Text("正在加载更早记录…")
                            .font(.caption)
                            .foregroundStyle(.secondary)
                    }
                    .frame(maxWidth: .infinity)
                    .listRowSeparator(.hidden)
                    .listRowBackground(Color.clear)
                    .listRowInsets(EdgeInsets(top: 8, leading: 16, bottom: 4, trailing: 16))
                } else if session.hasEarlierHistory {
                    HStack {
                        Spacer()
                        Button {
                            let anchorID = transcriptRows.first?.id
                            Task {
                                await loadEarlierPreservingAnchor(proxy: proxy, anchorID: anchorID, autoTriggered: false)
                            }
                        } label: {
                            Label("加载更早记录", systemImage: "clock.arrow.circlepath")
                                .font(.caption.weight(.medium))
                                .padding(.horizontal, 12)
                                .padding(.vertical, 6)
                                .background(.thinMaterial, in: Capsule())
                        }
                        .buttonStyle(.borderless)
                        .disabled(!client.ready)
                        Spacer()
                    }
                    .onAppear {
                        guard !followsLatest,
                              !session.loading,
                              !session.loadingEarlier,
                              client.ready,
                              Date() >= autoLoadEarlierCooldownUntil else { return }
                        let anchorID = transcriptRows.first?.id
                        Task {
                            await loadEarlierPreservingAnchor(proxy: proxy, anchorID: anchorID, autoTriggered: true)
                        }
                    }
                    .listRowSeparator(.hidden)
                    .listRowBackground(Color.clear)
                    .listRowInsets(EdgeInsets(top: 8, leading: 16, bottom: 6, trailing: 16))
                }
                if session.timeline.revert != nil {
                    Label("电脑上有待确认的回退操作", systemImage: "arrow.uturn.backward")
                        .font(.footnote)
                        .listRowSeparator(.hidden)
                        .listRowBackground(Color.clear)
                        .listRowInsets(EdgeInsets(top: 6, leading: 16, bottom: 6, trailing: 16))
                }
                ForEach(transcriptRows) { row in
                    RemoteTranscriptRowView(
                        sessionID: session.summary.id,
                        row: row,
                        isCopied: copiedMessageID == row.messageKey,
                        isInlineSelecting: inlineSelectingRowID == row.id,
                        inlineTapPoint: inlineSelectingRowID == row.id ? inlineSelectingTapPoint : nil,
                        client: client,
                        onPreviewFile: { file in
                            guard sessionViewVisible else { return }
                            previewingFile = file
                        },
                        onSelectText: { selectingMessageText = $0 },
                        onBeginInlineSelect: { tapPoint in
                            composing = false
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
                            let existing = session.draft.trimmingCharacters(in: .whitespacesAndNewlines)
                            session.edit(existing.isEmpty ? quoted : "\(session.draft)\n\(quoted)")
                            composing = true
                        },
                        onCopy: { key, text in
                            UIPasteboard.general.string = text
                            copiedMessageID = key
                            Task {
                                try? await Task.sleep(for: .seconds(1.5))
                                if copiedMessageID == key { copiedMessageID = nil }
                            }
                        },
                        onRevealTick: { scheduleStreamingPin(proxy) },
                        onRevealComplete: { session.markRevealComplete($0) }
                    )
                    .equatable()
                    .id(row.id)
                    .listRowSeparator(.hidden)
                    .listRowBackground(Color.clear)
                    .listRowInsets(row.rowInsets)
                }
                ForEach(session.outbox) { item in
                    OutboxView(item: item,
                        retry: { Task { await session.retry(item) } },
                        reconcile: { Task { await session.reconcile(item) } },
                        dismiss: { session.dismissOutbox(item.id) })
                    .listRowSeparator(.hidden)
                    .listRowBackground(Color.clear)
                    .listRowInsets(EdgeInsets(top: 10, leading: 16, bottom: 10, trailing: 16))
                }
                if let trailingLiveMessage {
                    MessageView(
                        sessionID: session.summary.id,
                        message: trailingLiveMessage,
                        animateStreaming: false,
                        client: client,
                        onPreviewFile: { file in
                            guard sessionViewVisible else { return }
                            previewingFile = file
                        },
                        onRevealTick: { scheduleStreamingPin(proxy) },
                        onRevealComplete: { session.markRevealComplete(trailingLiveMessage.messageID) }
                    )
                    .transaction { $0.animation = nil }
                    .listRowSeparator(.hidden)
                    .listRowBackground(Color.clear)
                    .listRowInsets(EdgeInsets(top: 10, leading: 16, bottom: 10, trailing: 16))
                } else if (hasActiveOutgoingPrompt || running) && !hasLiveAssistantBubble && activePendingQuestion == nil && permissionCount == 0 {
                    HStack(alignment: .top, spacing: 0) {
                        HStack(alignment: .center, spacing: 8) {
                            TypingDotsView()
                        }
                        .padding(.horizontal, 16)
                        .padding(.vertical, 13)
                        .background(Color.secondary.opacity(0.10), in: ChatBubbleShape(isFromCurrentUser: false))
                        Spacer(minLength: 40)
                    }
                    .accessibilityIdentifier("remotePendingTypingDots")
                    .accessibilityLabel("电脑正在处理")
                    .listRowSeparator(.hidden)
                    .listRowBackground(Color.clear)
                    .listRowInsets(EdgeInsets(top: 10, leading: 16, bottom: 10, trailing: 16))
                }
                if hasPendingContent {
                    PendingView(
                        client: client,
                        session: session,
                        onOpenQuestion: { request in
                            questionError = nil
                            activeQuestionSheet = request
                        }
                    )
                    .id("pending-requests")
                    .listRowSeparator(.hidden)
                    .listRowBackground(Color.clear)
                    .listRowInsets(EdgeInsets(top: 8, leading: 16, bottom: 8, trailing: 16))
                }
                // A real anchor at the end scrolls past the last bubble, which
                // anchoring to a message cannot do while it grows.
                Color.clear
                    .frame(height: 1)
                    .id(bottomID)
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
                        if userDragging || (!session.loading && !session.loadingEarlier && Date() >= suppressUnpinUntil) {
                            if followsLatest { followsLatest = false }
                        }
                    }
            }
            .listStyle(.plain)
            .scrollContentBackground(.hidden)
            .listSectionSpacing(0)
            .environment(\.defaultMinListRowHeight, 1)
            .background(Color(.systemBackground))
            .scrollDismissesKeyboard(.interactively)
            .simultaneousGesture(TapGesture().onEnded { if composing { composing = false } })
            .modifier(
                TranscriptScrollTrackingModifier(
                    onDraggingChanged: { dragging in
                        userDragging = dragging
                        session.isUserDragging = dragging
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
                        } else if userDragging || (!session.loading && !session.loadingEarlier && Date() >= suppressUnpinUntil) {
                            if followsLatest { followsLatest = false }
                        }
                    },
                    onOverflowBelowChanged: { overflow in
                        hasOverflowBelow = overflow
                    },
                    onScrollIdle: {
                        if (!bottomAnchorVisible && !session.loading && !session.loadingEarlier)
                            || (!isNearBottom && !session.loading && !session.loadingEarlier && Date() >= suppressUnpinUntil) {
                            if followsLatest { followsLatest = false }
                        } else if isNearBottom && bottomAnchorVisible && !followsLatest {
                            followsLatest = true
                        }
                    }
                )
            )
            .refreshable {
                if session.hasEarlierHistory && client.ready {
                    await loadEarlierPreservingAnchor(proxy: proxy, anchorID: transcriptRows.first?.id, autoTriggered: false)
                } else {
                    await session.refresh()
                }
            }
            .onChange(of: session.summary.id) { _, _ in
                didInitialPin = false
                autoLoadEarlierCooldownUntil = .distantPast
                streamingPinTask?.cancel()
                streamingPinTask = nil
                hasOverflowBelow = false
                followsLatest = true
                isNearBottom = true
                bottomAnchorVisible = true
                userDragging = false
                session.isUserDragging = false
                inlineSelectingRowID = nil
                inlineSelectingTapPoint = nil
                schedulePin(proxy, followUp: true)
            }
            .onChange(of: composing) { _, active in
                if active {
                    inlineSelectingRowID = nil
                    inlineSelectingTapPoint = nil
                    followsLatest = true
                    schedulePin(proxy, followUp: true)
                }
            }
            .onChange(of: session.loading) { wasLoading, isLoading in
                if wasLoading && !isLoading {
                    let shouldPin = !didInitialPin || followsLatest
                    didInitialPin = true
                    guard shouldPin, !userDragging else { return }
                    followsLatest = true
                    schedulePin(proxy, followUp: true)
                }
            }
            .onChange(of: session.revision) { _, _ in scheduleStreamingPin(proxy) }
            .onChange(of: session.outbox.count) { _, _ in
                followsLatest = true
                schedulePin(proxy, followUp: true)
            }
            .onAppear { schedulePin(proxy, followUp: true) }
            .onChange(of: jumpTarget) { _, target in
                guard let target else { return }
                jumpTarget = nil
                followsLatest = false
                jump(proxy, to: target)
            }
            .overlay {
                if visibleMessages.isEmpty && session.outbox.isEmpty && (session.loading || !client.ready) {
                    VStack(spacing: 10) {
                        ProgressView()
                        Text(client.ready ? "正在读取历史记录…" : "正在连接电脑…")
                            .font(.subheadline)
                            .foregroundStyle(.secondary)
                    }
                    .padding(.horizontal, 18)
                    .padding(.vertical, 14)
                    .background(.ultraThinMaterial, in: RoundedRectangle(cornerRadius: 14, style: .continuous))
                }
            }
            .overlay(alignment: .bottomTrailing) {
                if !followsLatest || (!bottomAnchorVisible && !running && session.streamingIDs.isEmpty && !session.loading && Date() >= suppressUnpinUntil) {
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
                    .accessibilityIdentifier("jumpLatest")
                }
            }
            .safeAreaInset(edge: .top) { sessionBanner(proxy) }
        }
        .sheet(isPresented: Binding(
            get: { selectingMessageText != nil },
            set: { if !$0 { selectingMessageText = nil } }
        )) {
            if let text = selectingMessageText {
                SelectableTextSheet(text: text)
            }
        }
        .safeAreaInset(edge: .bottom) { composer }
        .navigationTitle(session.timeline.title.isEmpty ? session.summary.title : session.timeline.title)
        .navigationBarTitleDisplayMode(.inline)
        .toolbar {
            if showsSidebarToggle, let onSidebar {
                ToolbarItem(placement: .topBarLeading) {
                    Button(action: onSidebar) { Image(systemName: "list.bullet") }
                        .accessibilityLabel("会话侧栏").accessibilityIdentifier("sessionSidebar")
                }
            }
            ToolbarItem(placement: .topBarTrailing) {
                MiaoPricingBadge(compact: true)
            }
            ToolbarItem(placement: .topBarTrailing) {
                Button { searchPresented = true } label: { Image(systemName: "magnifyingglass") }
                    .accessibilityLabel("搜索消息")
                    .keyboardShortcut("k", modifiers: .command)
            }
            if let onNewSession {
                ToolbarItem(placement: .topBarTrailing) {
                    Button { onNewSession() } label: { Image(systemName: "square.and.pencil") }
                        .accessibilityIdentifier("remoteTopNewSession")
                        .accessibilityLabel("新会话")
                }
            }
            ToolbarItem(placement: .topBarTrailing) {
                Button { composing = false; menuPresented = true } label: { Image(systemName: "ellipsis.circle") }.accessibilityLabel("会话菜单")
                    .accessibilityIdentifier("sessionMenu").accessibilityValue(client.connectionDescription).disabled(!client.ready)
            }
        }
        .sheet(isPresented: $menuPresented, onDismiss: {
            let action = selectedAction
            selectedAction = nil
            if action == "rename" {
                title = session.timeline.title.isEmpty ? session.summary.title : session.timeline.title
                renamePresented = true
            }
            if action == "selection" { selectionPresented = true }
            if action == "usage" { runInspectionCommand("/usage") }
            if action == "search" { searchPresented = true }
            if action == "diff" { Task { await session.loadDiff(); diffPresented = session.diff != nil } }
            if action == "toggleArchive" {
                let targetArchived = !isSessionArchived
                Task {
                    let ok = await session.command(
                        .sessionArchive,
                        kind: .sessionArchive,
                        payload: .object(["archived": .bool(targetArchived)])
                    )
                    if ok {
                        await client.refreshLists()
                        if targetArchived { onClosed?() }
                    }
                }
            }
            if action == "closeTerminal" || action == "closeOnly" || action == "deleteSession" {
                closeConfirmMode = action
            }
        }) {
            NavigationStack {
                Form {
                    if client.record.grant.permissions.contains(.sessionSelection) {
                        Button("Agent / 模型") { selectedAction = "selection"; menuPresented = false }
                    }
                    Button("使用限额与用量") { selectedAction = "usage"; menuPresented = false }
                    Button("搜索消息") { selectedAction = "search"; menuPresented = false }
                        .accessibilityIdentifier("searchMessages")
                    Button("查看文件变化") { selectedAction = "diff"; menuPresented = false }
                    if client.record.grant.permissions.contains(.sessionRename) {
                        Button("重命名") { selectedAction = "rename"; menuPresented = false }
                        if session.summary.projectID != "mtty" {
                            Button {
                                selectedAction = "toggleArchive"
                                menuPresented = false
                            } label: {
                                Label(
                                    isSessionArchived ? "取消归档" : "归档会话",
                                    systemImage: isSessionArchived ? "tray.and.arrow.up" : "archivebox"
                                )
                            }
                        }
                    }
                    ShareLink(item: transcriptText) {
                        Label("导出对话", systemImage: "square.and.arrow.up")
                    }
                    .disabled(session.displayed.isEmpty)
                    if let share = session.summary.share {
                        ShareLink(item: share) {
                            Label("分享会话链接", systemImage: "link")
                        }
                        Button("复制会话链接") {
                            UIPasteboard.general.string = share
                        }
                    }
                    Button("复制最后回复") {
                        if let text = lastAssistantText { UIPasteboard.general.string = text }
                    }
                    .disabled(lastAssistantText == nil)
                    if client.record.grant.permissions.contains(.sessionDelete) {
                        Section {
                            if session.summary.projectID == "mtty" {
                                Button(role: .destructive) {
                                    selectedAction = "closeTerminal"
                                    menuPresented = false
                                } label: {
                                    Label("关闭电脑端终端页面", systemImage: "xmark.square")
                                }
                            } else {
                                if session.summary.active {
                                    Button {
                                        selectedAction = "closeOnly"
                                        menuPresented = false
                                    } label: {
                                        Label("关闭电脑端页面", systemImage: "xmark.square")
                                    }
                                }
                                Button(role: .destructive) {
                                    selectedAction = "deleteSession"
                                    menuPresented = false
                                } label: {
                                    Label("永久删除会话", systemImage: "trash")
                                }
                            }
                        }
                    }
                }
                .navigationTitle("会话操作")
                .toolbar { ToolbarItem(placement: .cancellationAction) { Button("关闭") { menuPresented = false } } }
            }
            .presentationDetents([.medium])
        }
        .alert(
            closeConfirmMode == "closeTerminal"
                ? "关闭电脑端终端页面？"
                : (closeConfirmMode == "closeOnly" ? "关闭电脑端页面？" : "永久删除会话？"),
            isPresented: Binding(get: { closeConfirmMode != nil }, set: { if !$0 { closeConfirmMode = nil } })
        ) {
            if let mode = closeConfirmMode {
                Button(mode == "deleteSession" ? "永久删除" : "关闭页面", role: .destructive) {
                    closeConfirmMode = nil
                    Task {
                        let closeOnly = mode == "closeOnly"
                        let payload: JSONValue = closeOnly ? .object(["closeOnly": .bool(true)]) : .object([:])
                        let ok = await session.command(.sessionRemove, kind: .sessionRemove, payload: payload)
                        if ok {
                            await client.refreshLists()
                            if !closeOnly {
                                onClosed?()
                            }
                        }
                    }
                }
            }
            Button("取消", role: .cancel) { closeConfirmMode = nil }
        } message: {
            let name = session.timeline.title.isEmpty ? session.summary.title : session.timeline.title
            if closeConfirmMode == "closeTerminal" {
                Text("将关闭电脑 mtty 中的「\(name)」终端标签页，页面内正在运行的进程也会停止。")
            } else if closeConfirmMode == "closeOnly" {
                Text("将关闭电脑 mtty 中打开的「\(name)」标签页，后续可在终端输入 /resume 恢复会话。")
            } else {
                Text("将从电脑永久删除会话「\(name)」并关闭对应页面，此操作无法撤销。")
            }
        }
        .onAppear {
            session.appear()
            syncPendingQuestionPopup()
        }
        .onDisappear { speech.stop(); session.disappear() }
        .onChange(of: phase) { _, value in if value == .background { speech.stop(); composing = false } }
        .onChange(of: activePendingQuestion?.id) { _, _ in
            syncPendingQuestionPopup()
        }
        .sheet(item: $activeQuestionSheet, onDismiss: {
            if let current = activePendingQuestion {
                dismissedQuestionIDs.insert(current.id)
            }
        }) { request in
            QuestionPromptSheet(
                request: request,
                sourceLabel: remoteQuestionSourceLabel,
                sourceIcon: "desktopcomputer",
                busy: questionSubmitting,
                submitted: questionSubmitted,
                error: questionError,
                canReply: client.record.grant.permissions.contains(.questionReply) && client.ready,
                onSubmit: { answers in
                    submitRemoteQuestion(request, answers: answers, reject: false)
                },
                onSkip: {
                    submitRemoteQuestion(request, answers: [], reject: true)
                }
            )
            .presentationDetents([.medium, .large])
            .presentationDragIndicator(.visible)
            .presentationCornerRadius(28)
        }
        .sheet(isPresented: $diffPresented) {
            NavigationStack {
                ScrollView { if let diff = session.diff { DiffView(diff: diff) } }
                    .navigationTitle("文件变化")
                    .toolbar { Button("关闭") { diffPresented = false } }
            }
        }
        .sheet(isPresented: $searchPresented) {
            MessageSearchView(messages: session.displayed) { jumpTarget = $0 }
        }
        .sheet(isPresented: $selectionPresented) {
            SessionSelectionView(client: client, session: session) {
                Task { await refreshSelectionSummary() }
            }
            .presentationDetents([.height(450), .large])
            .presentationDragIndicator(.visible)
            .presentationCornerRadius(28)
        }
        .task(id: "\(session.summary.id):\(client.ready)") {
            await refreshSelectionSummary()
        }
        .onChange(of: session.revision) { _, _ in
            guard session.summary.projectID == "mtty", client.ready else { return }
            scheduleSelectionRefresh()
        }
        .onChange(of: session.displayed.count) { _, _ in
            guard session.summary.projectID == "mtty", client.ready, !session.loadingEarlier else { return }
            scheduleSelectionRefresh()
        }
        .onChange(of: running) { _, isRunning in
            guard !isRunning, session.summary.projectID == "mtty", client.ready else { return }
            scheduleSelectionRefresh()
        }
        .onAppear {
            sessionViewVisible = true
        }
        .onChange(of: session.summary.id) { _, _ in
            previewingFile = nil
        }
        .onDisappear {
            sessionViewVisible = false
            previewingFile = nil
            selectionRefreshTask?.cancel()
            selectionRefreshTask = nil
            selectionRefreshPending = false
        }
        .sheet(item: $previewingFile) { file in
            RemoteFilePreviewSheet(file: file)
        }
        .sheet(isPresented: $renamePresented) {
            RenameSessionView(initialTitle: title) { value in
                Task { _ = await session.command(.sessionRename, kind: .sessionRename, payload: .object(["title": .string(value)])) }
            }
        }
        .sheet(item: $commandInspection) { state in
            CommandInspectionSheet(
                state: state,
                onRefresh: { runInspectionCommand(state.command) },
                onSendAsPrompt: {
                    commandInspection = nil
                    session.edit(state.command)
                    Task { await session.send(queue: false, attachments: []) }
                }
            )
            .presentationDetents([.medium, .large])
            .presentationDragIndicator(.visible)
        }
    }

    private var inferredTranscriptRuntime: SessionSelectionSummary? {
        guard session.summary.projectID == "mtty" else { return nil }
        guard let lastAssistant = session.displayed.last(where: { $0["type"]?.string == "assistant" }) else {
            return nil
        }
        let agentID = (lastAssistant["agent"]?.string ?? "").trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        switch agentID {
        case "agy":
            return SessionSelectionSummary(
                runtimeID: "agy",
                runtimeName: "Antigravity (agy)",
                runtimeKind: "terminal",
                currentAgent: nil,
                currentModelName: nil,
                currentVariant: nil
            )
        case "codex":
            return SessionSelectionSummary(
                runtimeID: "codex",
                runtimeName: "Codex",
                runtimeKind: "terminal",
                currentAgent: nil,
                currentModelName: nil,
                currentVariant: nil
            )
        case "claude":
            return SessionSelectionSummary(
                runtimeID: "claude",
                runtimeName: "Claude Code",
                runtimeKind: "terminal",
                currentAgent: nil,
                currentModelName: nil,
                currentVariant: nil
            )
        case "gemini":
            return SessionSelectionSummary(
                runtimeID: "gemini",
                runtimeName: "Gemini CLI",
                runtimeKind: "terminal",
                currentAgent: nil,
                currentModelName: nil,
                currentVariant: nil
            )
        case "miao":
            return SessionSelectionSummary(
                runtimeID: "miao",
                runtimeName: "miao",
                runtimeKind: "terminal",
                currentAgent: nil,
                currentModelName: nil,
                currentVariant: nil
            )
        default:
            return nil
        }
    }

    private var effectiveSelectionSummary: SessionSelectionSummary {
        if let selectionSummary {
            if selectionSummary.runtimeID == "terminal",
               session.displayed.count > selectionFetchedMessageCount,
               let inferred = inferredTranscriptRuntime {
                return inferred
            }
            return selectionSummary
        }
        if let inferred = inferredTranscriptRuntime {
            return inferred
        }
        if session.summary.projectID == "mtty" {
            return SessionSelectionSummary(
                runtimeID: "terminal",
                runtimeName: "终端 Shell",
                runtimeKind: "terminal",
                currentAgent: nil,
                currentModelName: nil,
                currentVariant: nil
            )
        }
        return SessionSelectionSummary(
            runtimeID: "miao",
            runtimeName: "miao",
            runtimeKind: "miao",
            currentAgent: nil,
            currentModelName: nil,
            currentVariant: nil
        )
    }

    /// A banner that survives scrolling. Shows the current runtime environment
    /// (mtty terminal / agy / codex / claude / gemini / miao) plus any urgent
    /// connection, error, question or approval notice.
    private var isSessionArchived: Bool {
        for list in client.lists.values {
            if let latest = list.first(where: { $0.id == session.summary.id }) {
                return latest.archived
            }
        }
        return session.summary.archived
    }

    @ViewBuilder private func sessionBanner(_ proxy: ScrollViewProxy) -> some View {
        VStack(spacing: 0) {
            runtimeStatusBar
            if isSessionArchived {
                bannerRow(
                    icon: "archivebox.fill",
                    text: "该会话已归档",
                    tint: .brown,
                    action: client.record.grant.permissions.contains(.sessionRename) ? "取消归档" : nil
                ) {
                    Task {
                        let ok = await session.command(
                            .sessionArchive,
                            kind: .sessionArchive,
                            payload: .object(["archived": .bool(false)])
                        )
                        if ok { await client.refreshLists() }
                    }
                }
            }
            if !client.ready {
                bannerRow(icon: "wifi.slash", text: client.connectionDescription, tint: .orange)
            } else if let error = session.error ?? client.error {
                bannerRow(icon: "exclamationmark.triangle.fill", text: error, tint: .red, action: "重试") {
                    Task { await session.refresh() }
                }
            } else if permissionCount > 0 {
                bannerRow(icon: "hand.raised.fill", text: "\(permissionCount) 项权限等待确认", tint: .orange, action: "查看") {
                    followsLatest = false
                    jump(proxy, to: "pending-requests")
                }
            }
        }
    }

    @ViewBuilder private var runtimeStatusBar: some View {
        let info = effectiveSelectionSummary
        let canSelect = client.ready && client.record.grant.permissions.contains(.sessionSelection) && info.runtimeID != "terminal"
        let rowContent = HStack(spacing: 6) {
            Image(systemName: info.statusIcon)
                .font(.caption.weight(.semibold))
                .foregroundStyle(info.statusTint)
            Text(info.statusTitle)
                .font(.caption.weight(.semibold))
                .foregroundStyle(.primary)
                .lineLimit(1)
            if let hint = info.statusHint {
                Text("·")
                    .font(.caption)
                    .foregroundStyle(.secondary)
                Text(hint)
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
                    .truncationMode(.tail)
            }
            Spacer(minLength: 4)
            if canSelect {
                Image(systemName: "chevron.right")
                    .font(.caption2.weight(.semibold))
                    .foregroundStyle(.secondary)
            }
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 8)
        .frame(maxWidth: .infinity, alignment: .leading)
        .contentShape(Rectangle())

        Group {
            if canSelect {
                Button {
                    composing = false
                    selectionPresented = true
                } label: {
                    rowContent
                }
                .buttonStyle(.plain)
                .accessibilityLabel("\(info.statusTitle)，切换模型与模式")
            } else {
                rowContent
            }
        }
        .background {
            Rectangle()
                .fill(.bar)
                .overlay(info.statusTint.opacity(0.08))
        }
        .overlay(alignment: .bottom) {
            Divider().opacity(0.45).allowsHitTesting(false)
        }
        .accessibilityElement(children: .combine)
        .accessibilityIdentifier("runtimeStatusBanner")
    }

    private func bannerRow(icon: String, text: String, tint: Color,
                           action: String? = nil, perform: (() -> Void)? = nil) -> some View {
        HStack(spacing: 8) {
            Image(systemName: icon)
            Text(text).font(.footnote).lineLimit(2)
            Spacer(minLength: 4)
            if let action, let perform {
                Button(action, action: perform).font(.footnote.weight(.semibold))
            }
        }
        .foregroundStyle(tint)
        .padding(.horizontal, 12).padding(.vertical, 8)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background {
            Rectangle()
                .fill(.bar)
                .overlay(tint.opacity(0.12))
        }
    }

    private func syncPendingQuestionPopup() {
        guard let pending = activePendingQuestion else {
            activeQuestionSheet = nil
            dismissedQuestionIDs.removeAll()
            questionSubmitting = false
            questionSubmitted = false
            questionError = nil
            return
        }
        if !dismissedQuestionIDs.contains(pending.id), activeQuestionSheet?.id != pending.id {
            questionError = nil
            questionSubmitted = false
            activeQuestionSheet = pending
        }
    }

    private func submitRemoteQuestion(_ request: QuestionPromptRequest, answers: [[String]], reject: Bool) {
        guard !questionSubmitting else { return }
        questionSubmitting = true
        questionSubmitted = false
        questionError = nil
        let payload: JSONValue
        if reject {
            payload = .object([
                "requestID": .string(request.id),
                "reject": .bool(true),
            ])
        } else {
            payload = .object([
                "requestID": .string(request.id),
                "answers": .array(answers.map { .array($0.map(JSONValue.string)) }),
            ])
        }
        let summaryText = reject
            ? "已跳过该提问"
            : {
                let joined = answers.flatMap { $0 }.joined(separator: "、")
                return joined.isEmpty ? "已提交回答" : "已提交回答：\(joined)"
            }()
        Task {
            let ok = await session.command(.questionReply, kind: .questionReply, payload: payload)
            questionSubmitting = false
            if ok {
                UINotificationFeedbackGenerator().notificationOccurred(.success)
                questionSubmitted = true
                dismissedQuestionIDs.insert(request.id)
                session.markQuestionAnswered(request.id)
                notice = summaryText
                try? await Task.sleep(for: .milliseconds(260))
                activeQuestionSheet = nil
                questionSubmitted = false
                await session.refresh()
                try? await Task.sleep(for: .seconds(4))
                if notice == summaryText { notice = nil }
            } else {
                UINotificationFeedbackGenerator().notificationOccurred(.error)
                questionError = session.error ?? "提交回答失败，请稍后重试。"
            }
        }
    }

    private func remotePendingQuestionBar(_ request: QuestionPromptRequest) -> some View {
        Button {
            UIImpactFeedbackGenerator(style: .light).impactOccurred()
            questionError = nil
            activeQuestionSheet = request
        } label: {
            HStack(spacing: 8) {
                Image(systemName: "questionmark.circle.fill")
                    .font(.subheadline)
                    .foregroundStyle(Color.blue)
                Text(request.questions.first?.question ?? "电脑有待回答的提问")
                    .font(.footnote.weight(.medium))
                    .foregroundStyle(.primary)
                    .lineLimit(1)
                Spacer(minLength: 4)
                Text("弹出回答")
                    .font(.caption.weight(.semibold))
                    .foregroundStyle(.white)
                    .padding(.horizontal, 10)
                    .padding(.vertical, 5)
                    .background(Color.blue, in: Capsule())
            }
            .padding(.horizontal, 14)
            .padding(.vertical, 10)
            .background(Color(uiColor: .secondarySystemGroupedBackground), in: RoundedRectangle(cornerRadius: 16, style: .continuous))
            .overlay(
                RoundedRectangle(cornerRadius: 16, style: .continuous)
                    .strokeBorder(Color.blue.opacity(0.28), lineWidth: 1)
            )
            .shadow(color: .black.opacity(0.06), radius: 8, y: 2)
        }
        .buttonStyle(.plain)
    }

    private var hasPendingContent: Bool {
        if !(session.pending["permissions"]?.array?.isEmpty ?? true) { return true }
        if !(session.pending["inputs"]?["data"]?.array?.isEmpty ?? true) { return true }
        return false
    }

    @MainActor
    private struct RemoteTranscriptRowView: View, Equatable {
        let sessionID: String
        let row: RemoteTranscriptRow
        let isCopied: Bool
        let isInlineSelecting: Bool
        let inlineTapPoint: CGPoint?
        let client: HostClient
        let onPreviewFile: (RemoteDownloadedFile) -> Void
        let onSelectText: (String) -> Void
        let onBeginInlineSelect: (CGPoint) -> Void
        let onEndInlineSelect: () -> Void
        let onAskAboutSelection: (String) -> Void
        let onCopy: (String, String) -> Void
        let onRevealTick: () -> Void
        let onRevealComplete: (String) -> Void

        nonisolated static func == (lhs: Self, rhs: Self) -> Bool {
            lhs.sessionID == rhs.sessionID
                && lhs.row == rhs.row
                && lhs.isCopied == rhs.isCopied
                && lhs.isInlineSelecting == rhs.isInlineSelecting
                && lhs.inlineTapPoint == rhs.inlineTapPoint
        }

        var body: some View {
            switch row.kind {
            case .standard(let indexed, let showDivider, let animateStreaming):
                VStack(alignment: .leading, spacing: 12) {
                    if showDivider {
                        Divider()
                            .opacity(0.35)
                            .padding(.vertical, 6)
                    }
                    MessageView(
                        sessionID: sessionID,
                        message: indexed.message,
                        animateStreaming: animateStreaming,
                        isInlineSelecting: isInlineSelecting,
                        inlineTapPoint: inlineTapPoint,
                        client: client,
                        onPreviewFile: onPreviewFile,
                        onBeginInlineSelect: onBeginInlineSelect,
                        onEndInlineSelect: onEndInlineSelect,
                        onAskAboutSelection: onAskAboutSelection,
                        onRevealTick: onRevealTick,
                        onRevealComplete: { onRevealComplete(indexed.message.messageID) }
                    )
                    .equatable()
                }
            case .userChunk(let chunk, let position, let fullText, let showDivider):
                VStack(alignment: .leading, spacing: 12) {
                    if showDivider {
                        Divider()
                            .opacity(0.35)
                            .padding(.vertical, 6)
                    }
                    VStack(alignment: .trailing, spacing: 4) {
                        HStack(alignment: .bottom) {
                            Spacer(minLength: 56)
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
                                    isShortSingle: false,
                                    verticalPadding: 12
                                )
                            )
                        }
                    }
                }
                .contextMenu {
                    Button { UIPasteboard.general.string = fullText } label: {
                        Label("复制", systemImage: "doc.on.doc")
                    }
                    Button { onSelectText(fullText) } label: {
                        Label("选择文本", systemImage: "text.cursor")
                    }
                }
            case .assistantChunk(let chunk, let position, let fullText):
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
                                    let remotePath = url.path
                                    guard !remotePath.isEmpty else { return }
                                    if let cached = client.cachedDownloadedFile(path: remotePath) {
                                        onPreviewFile(cached)
                                        return
                                    }
                                    Task {
                                        if let downloaded = try? await client.downloadRemoteFileToTemp(path: remotePath, onProgress: { _ in }) {
                                            onPreviewFile(downloaded)
                                        }
                                    }
                                },
                                onAskAboutSelection: onAskAboutSelection
                            )
                            .fixedSize(horizontal: false, vertical: true)
                            .modifier(
                                AssistantBubbleSegmentBackground(
                                    position: position,
                                    isShortSingle: false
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
                                            let remotePath = url.path
                                            guard !remotePath.isEmpty else { return .handled }
                                            if let cached = client.cachedDownloadedFile(path: remotePath) {
                                                onPreviewFile(cached)
                                                return .handled
                                            }
                                            Task {
                                                if let downloaded = try? await client.downloadRemoteFileToTemp(path: remotePath, onProgress: { _ in }) {
                                                    onPreviewFile(downloaded)
                                                }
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
                                    isShortSingle: false
                                )
                            )
                        }
                        Spacer(minLength: 40)
                    }
                }
                .contextMenu {
                    Button { UIPasteboard.general.string = fullText } label: {
                        Label("复制", systemImage: "doc.on.doc")
                    }
                    Button { onSelectText(fullText) } label: {
                        Label("选择文本", systemImage: "text.cursor")
                    }
                }
            case .assistantFooter(let fullText, let message):
                VStack(alignment: .leading, spacing: 6) {
                    let fileRefs = extractRemoteFileReferences(from: fullText, message: message)
                    if !fileRefs.isEmpty {
                        HStack(alignment: .top, spacing: 0) {
                            RemoteFileCardList(
                                references: fileRefs,
                                client: client,
                                onPreview: onPreviewFile
                            )
                            .padding(.leading, 8)
                            Spacer(minLength: 40)
                        }
                    }
                    AssistantMetrics(message: message)
                        .padding(.leading, 14)
                    HStack(spacing: 14) {
                        Button {
                            onCopy(row.messageKey, fullText)
                        } label: {
                            Label(
                                isCopied ? "已复制" : "复制",
                                systemImage: isCopied ? "checkmark" : "doc.on.doc"
                            )
                        }
                        .buttonStyle(.borderless)
                        Button {
                            onSelectText(fullText)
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

    private func pin(_ proxy: ScrollViewProxy) {
        guard followsLatest, !userDragging else { return }
        suppressUnpinUntil = Date().addingTimeInterval(0.45)
        var transaction = Transaction()
        transaction.disablesAnimations = true
        withTransaction(transaction) {
            proxy.scrollTo(bottomID, anchor: .bottom)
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

    /// LazyVStack renders on demand: a second pass settles rows the first pass
    /// could not have materialized yet.
    private func jump(_ proxy: ScrollViewProxy, to id: String) {
        proxy.scrollTo(id, anchor: .top)
        Task { @MainActor in
            try? await Task.sleep(for: .milliseconds(120))
            proxy.scrollTo(id, anchor: .top)
        }
    }

    private var transcriptText: String {
        session.displayed.map { message in
            let role = switch message["type"]?.string {
            case "user": "我"
            case "assistant": "miao"
            default: message["type"]?.string ?? "记录"
            }
            return "**\(role)**\n\n" + readableText(message)
        }
        .filter { !$0.hasSuffix("\n\n") }
        .joined(separator: "\n\n---\n\n")
    }

    private var lastAssistantText: String? {
        session.displayed.last(where: { $0["type"]?.string == "assistant" })
            .map(readableText)
            .flatMap { $0.isEmpty ? nil : $0 }
    }

    private func readableText(_ message: JSONValue) -> String {
        let parts = [message["text"]?.string, message["summary"]?.string,
                     message["command"]?.string, message["output"]?.string]
            + (message["content"]?.array ?? []).compactMap { part in
                part["type"]?.string == "text" ? part["text"]?.string : nil
            }
        return parts.compactMap { $0 }.joined(separator: "\n")
    }

    private var composer: some View {
        VStack(spacing: 8) {
            if speech.active {
                VoiceInputPanel(speech: speech, tint: .accentColor,
                                onCancel: cancelDictation, onFinish: finishDictation)
                    .transition(.move(edge: .bottom).combined(with: .opacity))
            }
            VoiceInputNotice(speech: speech)
            if let notice {
                Text(notice).font(.caption).foregroundStyle(.secondary)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .accessibilityIdentifier("composerNotice")
            }
            if !session.queuedPrompts.isEmpty {
                QueuedPromptsView(prompts: session.queuedPrompts)
            }
            if let pending = activePendingQuestion {
                remotePendingQuestionBar(pending)
            }
            if client.record.grant.permissions.contains(.prompt) {
                if executionID != nil, !speech.active {
                    let immediateDisabled = !client.ready || client.sending(session.summary.id) || loadingMedia
                    HStack(spacing: 8) {
                        HStack(spacing: 6) {
                            ProgressView().controlSize(.mini)
                            Text("电脑正在执行")
                                .font(.caption)
                                .foregroundStyle(.secondary)
                        }
                        Spacer(minLength: 4)
                        Button {
                            sendImmediately()
                        } label: {
                            Label("立即发送", systemImage: "paperplane.fill")
                                .font(.caption.weight(.semibold))
                                .foregroundStyle(.white)
                                .padding(.horizontal, 12)
                                .padding(.vertical, 7)
                                .background(
                                    immediateDisabled ? Color.secondary.opacity(0.35) : Color.accentColor,
                                    in: Capsule()
                                )
                        }
                        .buttonStyle(.plain)
                        .accessibilityIdentifier("immediateSend")
                        .accessibilityLabel("立即发送")
                        .disabled(immediateDisabled)
                    }
                    .padding(.horizontal, 4)
                }
                if !attachments.isEmpty || loadingMedia {
                    composerAttachmentStrip
                }
                if !speech.active, let slashMatch = activeSlashToken(in: session.draft) {
                    let suggestions = matchingSlashCommands(for: slashMatch.query)
                    if !suggestions.isEmpty {
                        slashSuggestionBar(suggestions: suggestions, replacing: slashMatch.range)
                            .transition(.move(edge: .bottom).combined(with: .opacity))
                    }
                }
                composerInputCard
            } else { Text("此设备拥有只读会话权限").font(.footnote).foregroundStyle(.secondary) }
        }.padding(.horizontal, 12).padding(.top, 4).padding(.bottom, 6)
            .animation(.snappy(duration: 0.22), value: speech.active)
            .onChange(of: pickedPhotos) { _, items in
                guard !items.isEmpty else { return }
                Task { await loadPhotos(items) }
            }
            .photosPicker(
                isPresented: $photosPresented,
                selection: $pickedPhotos,
                maxSelectionCount: 4,
                matching: .any(of: [.images, .videos]),
                preferredItemEncoding: .current
            )
            .fileImporter(isPresented: $fileImporterPresented, allowedContentTypes: [.item], allowsMultipleSelection: true) { result in
                if case .success(let urls) = result {
                    loadFiles(urls)
                }
            }
    }

    private var composerAttachmentStrip: some View {
        ScrollView(.horizontal, showsIndicators: false) {
            HStack(spacing: 8) {
                ForEach(attachments) { item in
                    attachmentChip(for: item)
                }
                if loadingMedia {
                    HStack(spacing: 6) {
                        ProgressView().controlSize(.small)
                        Text("正在准备媒体…")
                            .font(.caption2)
                            .foregroundStyle(.secondary)
                    }
                    .padding(.horizontal, 10)
                    .frame(height: 56)
                    .background(Color.secondary.opacity(0.12), in: RoundedRectangle(cornerRadius: 8))
                }
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private func attachmentChip(for item: ComposerAttachment) -> some View {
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
                        .foregroundStyle(Color.accentColor)
                    Text(item.name)
                        .font(.caption2)
                        .lineLimit(1)
                    Text(ByteCountFormatter.string(fromByteCount: item.byteSize, countStyle: .file))
                        .font(.caption2)
                        .foregroundStyle(.secondary)
                }
                .padding(8)
                .frame(width: 112, height: 56, alignment: .leading)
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

    private var composerInputCard: some View {
        VStack(spacing: 10) {
            TextField(
                effectiveSelectionSummary.composerPlaceholder,
                text: Binding(get: { session.draft }, set: { session.edit($0) }),
                axis: .vertical
            )
                .focused($composing)
                .lineLimit(1...6)
                .font(.body)
                .textFieldStyle(.plain)
                .disabled(speech.active)
                .padding(.horizontal, 2)
                .accessibilityIdentifier("messageDraft")
            HStack(spacing: 8) {
                if client.capabilities.supportsAttachments, !speech.active {
                    Menu {
                        Button { photosPresented = true } label: {
                            Label("选择照片或视频", systemImage: "photo.on.rectangle")
                        }
                        Button { fileImporterPresented = true } label: {
                            Label("选择文件（最大 2GB）", systemImage: "doc")
                        }
                    } label: {
                        Image(systemName: "plus")
                            .font(.system(size: 19, weight: .medium))
                            .foregroundStyle(.primary)
                            .frame(width: 32, height: 32)
                    }
                    .accessibilityLabel("添加附件")
                    .accessibilityIdentifier("attachImage")
                }
                if !allSlashCommands.isEmpty, !speech.active {
                    Menu {
                        ForEach(allSlashCommands) { command in
                            Button {
                                let prefix = session.draft.isEmpty || session.draft.hasSuffix(" ") ? "" : " "
                                session.edit("\(session.draft)\(prefix)/\(command.name) ")
                            } label: {
                                Text(command.description.isEmpty ? "/\(command.name)" : "/\(command.name) · \(command.description)")
                            }
                        }
                    } label: {
                        Image(systemName: "slash.circle")
                            .font(.system(size: 18))
                            .foregroundStyle(.secondary)
                            .frame(width: 32, height: 32)
                    }
                    .accessibilityLabel("插入命令")
                }
                Spacer(minLength: 4)
                if running {
                    Toggle("排队", isOn: $queue)
                        .toggleStyle(.button)
                        .controlSize(.mini)
                        .font(.caption.weight(.medium))
                        .accessibilityIdentifier("queueInput")
                }
                if client.record.grant.permissions.contains(.sessionSelection), !speech.active {
                    composerModelPill
                }
                if !speech.active {
                    composerTrailingAction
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

    private var composerModelPill: some View {
        let info = effectiveSelectionSummary
        let label = info.modelPillLabel
        let icon = info.modelPillIcon
        let hasActiveModel = info.currentModelName?.isEmpty == false
        return Button { selectionPresented = true } label: {
            HStack(spacing: 4) {
                Image(systemName: icon)
                    .font(.caption2)
                Text(label)
                    .font(.caption.weight(.medium))
                    .lineLimit(1)
                    .truncationMode(.tail)
            }
            .foregroundStyle(hasActiveModel ? Color.primary.opacity(0.78) : Color.secondary)
            .padding(.horizontal, hasActiveModel ? 8 : 6)
            .padding(.vertical, 5)
            .background(hasActiveModel ? Color.primary.opacity(0.06) : Color.clear, in: Capsule())
        }
        .frame(maxWidth: 165, alignment: .trailing)
        .buttonStyle(.plain)
        .accessibilityLabel("切换 Agent 或模型")
    }

    private func scheduleSelectionRefresh() {
        if selectionRefreshTask != nil {
            selectionRefreshPending = true
            return
        }
        selectionRefreshTask = Task { @MainActor in
            defer {
                selectionRefreshTask = nil
                if selectionRefreshPending {
                    selectionRefreshPending = false
                    scheduleSelectionRefresh()
                }
            }
            try? await Task.sleep(for: .milliseconds(350))
            guard !Task.isCancelled else { return }
            await refreshSelectionSummary()
        }
    }

    private func refreshSelectionSummary() async {
        guard client.ready, client.record.grant.permissions.contains(.sessionSelection) else { return }
        do {
            let value = try await client.request(.selectionList, sessionID: session.summary.id)
            try Task.checkCancellation()
            let runtime = value["runtime"]
            let current = value["current"]
            let runtimeID = runtime?["id"]?.string ?? (session.summary.projectID == "mtty" ? "terminal" : "miao")
            let runtimeName = runtime?["name"]?.string ?? (runtimeID == "miao" ? "miao" : "终端")
            let runtimeKind = runtime?["kind"]?.string ?? (session.summary.projectID == "mtty" ? "terminal" : "miao")
            selectionSummary = SessionSelectionSummary(
                runtimeID: runtimeID,
                runtimeName: runtimeName,
                runtimeKind: runtimeKind,
                currentAgent: current?["agent"]?.string,
                currentModelName: current?["modelName"]?.string ?? current?["modelID"]?.string,
                currentVariant: current?["variant"]?.string
            )
            selectionFetchedMessageCount = session.displayed.count
        } catch {}
    }

    @ViewBuilder
    private var composerTrailingAction: some View {
        SpeechMicButton(speech: speech, identifier: "remoteDictate", action: startDictation)
        let hasPayload = !session.draft.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || !attachments.isEmpty
        if hasPayload {
            sendButton(session: session, client: client, running: running)
        } else if let executionID {
            Button {
                UIImpactFeedbackGenerator(style: .medium).impactOccurred()
                Task {
                    _ = await session.command(.sessionInterrupt, kind: .interrupt,
                        payload: .object(["executionID": .string(executionID)]))
                }
            } label: {
                Image(systemName: "stop.fill")
                    .font(.system(size: 13, weight: .bold))
                    .foregroundStyle(.white)
                    .frame(width: 34, height: 34)
                    .background(Color.accentColor, in: Circle())
            }
            .buttonStyle(.plain)
            .disabled(!client.ready || client.sending(session.summary.id))
            .accessibilityLabel("停止执行")
        } else {
            Button(action: startDictation) {
                Image(systemName: "waveform")
                    .font(.system(size: 15, weight: .semibold))
                    .foregroundStyle(.white)
                    .frame(width: 34, height: 34)
                    .background(Color.accentColor, in: Circle())
            }
            .buttonStyle(.plain)
            .disabled(speech.requesting)
            .accessibilityLabel("语音对话输入")
        }
    }

    private struct SlashSuggestion: Identifiable, Equatable {
        let name: String
        let description: String
        var id: String { name.lowercased() }
    }

    private static let builtinSlashCommands: [SlashSuggestion] = [
        SlashSuggestion(name: "accounts", description: "管理账号与凭据"),
        SlashSuggestion(name: "artifact", description: "查看或评审产物"),
        SlashSuggestion(name: "boost", description: "深度思考与多视角验证"),
        SlashSuggestion(name: "browser", description: "网页浏览与交互"),
        SlashSuggestion(name: "clear", description: "清空当前上下文"),
        SlashSuggestion(name: "compact", description: "压缩当前会话上下文"),
        SlashSuggestion(name: "context", description: "查看上下文占用"),
        SlashSuggestion(name: "copy", description: "复制内容"),
        SlashSuggestion(name: "cost", description: "查看当前会话费用与用量"),
        SlashSuggestion(name: "debug", description: "查看诊断信息"),
        SlashSuggestion(name: "diff", description: "查看文件变更"),
        SlashSuggestion(name: "exit", description: "退出当前终端会话"),
        SlashSuggestion(name: "fork", description: "从当前位置分叉新会话"),
        SlashSuggestion(name: "goal", description: "长任务目标模式"),
        SlashSuggestion(name: "grill-me", description: "交互式澄清设计方案"),
        SlashSuggestion(name: "help", description: "查看帮助与命令列表"),
        SlashSuggestion(name: "init", description: "初始化项目说明"),
        SlashSuggestion(name: "learn", description: "沉淀经验为长期规则"),
        SlashSuggestion(name: "limits", description: "查看配额与速率限制"),
        SlashSuggestion(name: "mcp", description: "查看 MCP 服务状态"),
        SlashSuggestion(name: "memory", description: "查看工作区记忆"),
        SlashSuggestion(name: "model", description: "切换或查看当前模型"),
        SlashSuggestion(name: "models", description: "列出可用模型"),
        SlashSuggestion(name: "new", description: "新建会话"),
        SlashSuggestion(name: "permissions", description: "查看或调整权限"),
        SlashSuggestion(name: "plan", description: "规划模式 / 制定计划"),
        SlashSuggestion(name: "quit", description: "退出当前程序"),
        SlashSuggestion(name: "quota", description: "查看当前套餐与配额限额"),
        SlashSuggestion(name: "recall", description: "检索历史消息"),
        SlashSuggestion(name: "redo", description: "重做上一步"),
        SlashSuggestion(name: "rename", description: "重命名当前会话"),
        SlashSuggestion(name: "resume", description: "恢复历史会话"),
        SlashSuggestion(name: "review", description: "代码评审"),
        SlashSuggestion(name: "schedule", description: "定时任务或提醒"),
        SlashSuggestion(name: "sessions", description: "切换会话列表"),
        SlashSuggestion(name: "status", description: "查看运行状态与用量"),
        SlashSuggestion(name: "teamwork", description: "多 Agent 协作模式"),
        SlashSuggestion(name: "theme", description: "切换外观主题"),
        SlashSuggestion(name: "undo", description: "撤销上一步"),
        SlashSuggestion(name: "usage", description: "查看智能体使用限额与用量"),
        SlashSuggestion(name: "worktrees", description: "管理 Git Worktree"),
    ]

    private var allSlashCommands: [SlashSuggestion] {
        var byKey: [String: SlashSuggestion] = [:]
        for item in Self.builtinSlashCommands {
            byKey[item.id] = item
        }
        for cmd in client.capabilities.commands {
            let trimmed = cmd.name.trimmingCharacters(in: .whitespacesAndNewlines)
            guard !trimmed.isEmpty else { continue }
            let key = trimmed.lowercased()
            let existing = byKey[key]
            let desc = cmd.description.isEmpty ? (existing?.description ?? "") : cmd.description
            byKey[key] = SlashSuggestion(name: trimmed, description: desc)
        }
        return byKey.values.sorted {
            $0.name.localizedCaseInsensitiveCompare($1.name) == .orderedAscending
        }
    }

    private func activeSlashToken(in draft: String) -> (range: Range<String.Index>, query: String)? {
        guard !draft.isEmpty else { return nil }
        let trailing = draft.lastIndex(where: { $0.isWhitespace || $0.isNewline })
        let tokenStart = trailing.map { draft.index(after: $0) } ?? draft.startIndex
        guard tokenStart < draft.endIndex, draft[tokenStart] == "/" else { return nil }
        let queryStart = draft.index(after: tokenStart)
        let query = String(draft[queryStart..<draft.endIndex])
        guard query.allSatisfy({ $0.isASCII && ($0.isLetter || $0.isNumber || "_.:-".contains($0)) }) else {
            return nil
        }
        return (tokenStart..<draft.endIndex, query.lowercased())
    }

    private func matchingSlashCommands(for query: String) -> [SlashSuggestion] {
        let commands = allSlashCommands
        if query.isEmpty { return commands }
        return commands.filter { $0.name.lowercased().hasPrefix(query) }
    }

    @ViewBuilder
    private func slashSuggestionBar(suggestions: [SlashSuggestion], replacing range: Range<String.Index>) -> some View {
        ScrollView {
            LazyVStack(spacing: 0) {
                ForEach(Array(suggestions.enumerated()), id: \.element.id) { index, item in
                    Button {
                        UIImpactFeedbackGenerator(style: .light).impactOccurred()
                        var updated = session.draft
                        updated.replaceSubrange(range, with: "/\(item.name) ")
                        session.edit(updated)
                    } label: {
                        HStack(spacing: 10) {
                            Text("/\(item.name)")
                                .font(.subheadline.monospaced().weight(.semibold))
                                .foregroundStyle(Color.accentColor)
                            if !item.description.isEmpty {
                                Text(item.description)
                                    .font(.caption)
                                    .foregroundStyle(.secondary)
                                    .lineLimit(1)
                                    .truncationMode(.tail)
                            }
                            Spacer(minLength: 0)
                        }
                        .padding(.horizontal, 14)
                        .padding(.vertical, 10)
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .accessibilityIdentifier("slashSuggestion-\(item.name)")
                    if index < suggestions.count - 1 {
                        Divider().padding(.leading, 14)
                    }
                }
            }
        }
        .frame(maxHeight: min(CGFloat(suggestions.count) * 40 + 4, 196))
        .background(drawerSurface, in: RoundedRectangle(cornerRadius: 16, style: .continuous))
        .overlay(
            RoundedRectangle(cornerRadius: 16, style: .continuous)
                .strokeBorder(Color.primary.opacity(0.08), lineWidth: 0.75)
        )
    }

    private static let inspectionSlashCommands: Set<String> = [
        "/usage", "/quota", "/limits", "/status", "/context", "/cost",
    ]

    private static func inspectionTitle(for command: String) -> String {
        switch command.lowercased() {
        case "/usage", "/quota", "/limits": return "智能体使用限额"
        case "/context": return "上下文占用"
        case "/cost": return "会话费用与用量"
        case "/status": return "会话状态与用量"
        default: return command
        }
    }

    private func runInspectionCommand(_ command: String) {
        let requestID = UUID()
        composing = false
        guard client.capabilities.supports("sessionCommands") else {
            commandInspection = CommandInspectionState(
                id: requestID,
                command: command,
                title: Self.inspectionTitle(for: command),
                loading: false,
                errorMessage: "此电脑端 miao-remote 尚未更新，暂不支持 \(command) 查询，请更新电脑端后重试。"
            )
            return
        }
        commandInspection = CommandInspectionState(
            id: requestID,
            command: command,
            title: Self.inspectionTitle(for: command),
            loading: true
        )
        Task {
            do {
                let response = try await client.request(
                    .sessionCommand,
                    sessionID: session.summary.id,
                    operationID: UUID(),
                    payload: .object(["command": .string(command)])
                )
                guard commandInspection?.id == requestID else { return }
                let parsed = CommandInspectionResult(from: response, fallbackCommand: command)
                commandInspection = CommandInspectionState(
                    id: requestID,
                    command: command,
                    title: parsed.title,
                    loading: false,
                    result: parsed
                )
            } catch {
                guard commandInspection?.id == requestID else { return }
                commandInspection = CommandInspectionState(
                    id: requestID,
                    command: command,
                    title: Self.inspectionTitle(for: command),
                    loading: false,
                    errorMessage: "无法从电脑获取 \(command) 结果，请确认电脑端 miao-remote 已更新或重试。"
                )
            }
        }
    }

    @ViewBuilder private func sendButton(session: RemoteSession, client: HostClient, running: Bool) -> some View {
        let disabled = !client.ready || client.sending(session.summary.id) || loadingMedia
            || (session.draft.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty && attachments.isEmpty)
            || session.draft.utf16.count > (client.capabilities.maxPromptCharacters ?? 65_536)
        Button {
            UIImpactFeedbackGenerator(style: .light).impactOccurred()
            speech.stop()
            let trimmedDraft = session.draft.trimmingCharacters(in: .whitespacesAndNewlines)
            let normalizedCommand = trimmedDraft.lowercased()
            if attachments.isEmpty, Self.inspectionSlashCommands.contains(normalizedCommand) {
                session.edit("")
                runInspectionCommand(normalizedCommand)
                return
            }
            // Queueing is a per-message choice, not a mode: a sticky toggle
            // silently queued every later message.
            let queued = running && queue
            queue = false
            notice = queued ? "已排队：这一轮结束后发送" : nil
            let sendingAttachments = attachments
            attachments = []
            Task {
                await session.send(queue: queued, attachments: sendingAttachments)
                if session.summary.projectID == "mtty" {
                    try? await Task.sleep(for: .milliseconds(900))
                    await refreshSelectionSummary()
                    try? await Task.sleep(for: .milliseconds(1600))
                    await refreshSelectionSummary()
                }
                if queued {
                    try? await Task.sleep(for: .seconds(3))
                    if notice?.hasPrefix("已排队") == true { notice = nil }
                }
            }
        } label: {
            Image(systemName: "arrow.up")
                .font(.system(size: 16, weight: .bold))
                .foregroundStyle(.white)
                .frame(width: 34, height: 34)
                .background(disabled ? Color.secondary.opacity(0.35) : Color.accentColor, in: Circle())
        }
        .buttonStyle(.plain)
        .disabled(disabled)
        .keyboardShortcut(.return, modifiers: .command)
        .accessibilityIdentifier("sendMessage")
        .accessibilityLabel("发送")
    }

    private func sendImmediately() {
        UIImpactFeedbackGenerator(style: .medium).impactOccurred()
        speech.stop()
        queue = false
        let trimmedDraft = session.draft.trimmingCharacters(in: .whitespacesAndNewlines)
        if trimmedDraft.isEmpty && attachments.isEmpty {
            notice = "已触发立即发送"
            Task {
                _ = await session.triggerImmediateSend()
                try? await Task.sleep(for: .seconds(2))
                if notice == "已触发立即发送" { notice = nil }
            }
            return
        }
        notice = nil
        let sendingAttachments = attachments
        attachments = []
        Task {
            await session.send(queue: false, immediate: true, attachments: sendingAttachments)
        }
    }

    private func startDictation() {
        composing = false
        UIImpactFeedbackGenerator(style: .light).impactOccurred()
        Task { await speech.start(text: session.draft, locale: speech.localeIdentifier) { expected, value in
            guard session.draft == expected else { return false }
            session.edit(value)
            return true
        } }
    }

    private func finishDictation() {
        speech.stop()
        UIImpactFeedbackGenerator(style: .light).impactOccurred()
        UIAccessibility.post(notification: .announcement, argument: "听写已结束，文字保留在输入框")
    }

    private func cancelDictation() {
        speech.cancel { session.edit($0) }
        UIAccessibility.post(notification: .announcement, argument: "已取消听写，恢复原草稿")
    }

    private func loadFiles(_ urls: [URL]) {
        let maxBytes: Int64 = 2 * 1024 * 1024 * 1024
        var next = attachments
        for url in urls.prefix(max(0, 8 - next.count)) {
            let scoped = url.startAccessingSecurityScopedResource()
            defer { if scoped { url.stopAccessingSecurityScopedResource() } }
            let size = (try? url.resourceValues(forKeys: [.fileSizeKey]).fileSize).map(Int64.init) ?? 0
            guard size > 0, size <= maxBytes else {
                notice = size > maxBytes ? "单个文件不能超过 2GB" : "无法读取所选文件"
                continue
            }
            let mime = UTType(filenameExtension: url.pathExtension)?.preferredMIMEType ?? "application/octet-stream"
            next.append(ComposerAttachment(id: UUID(), name: url.lastPathComponent, mimeType: mime, data: Data(), fileURL: url, byteSize: size))
        }
        attachments = next
    }

    private enum VideoLoadResult {
        case loaded(ComposerAttachment)
        case tooLarge
        case failed
    }

    private func loadPhotos(_ items: [PhotosPickerItem]) async {
        pickedPhotos = []
        notice = nil
        let maxBytes: Int64 = 2 * 1024 * 1024 * 1024
        let capacity = max(0, 8 - attachments.count)
        guard capacity > 0 else { return }
        loadingMedia = true
        defer { loadingMedia = false }
        var failedCount = 0
        var sizeExceeded = false
        for item in items.prefix(capacity) {
            guard attachments.count < 8 else { break }
            let isVideo = item.supportedContentTypes.contains {
                $0.conforms(to: .movie) || $0.conforms(to: .video)
            }
            if isVideo {
                switch await loadVideoAttachment(from: item, index: attachments.count + 1, maxBytes: maxBytes) {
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
                   Self.downscaledJPEG(data)
               }).value {
                attachments.append(ComposerAttachment(
                    id: UUID(),
                    name: "图片 \(attachments.count + 1).jpg",
                    mimeType: "image/jpeg",
                    data: jpeg
                ))
            } else {
                switch await loadVideoAttachment(from: item, index: attachments.count + 1, maxBytes: maxBytes) {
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
            notice = "单个文件不能超过 2GB"
        } else if failedCount > 0 {
            notice = "无法读取部分所选照片或视频"
        }
    }

    private func loadVideoAttachment(from item: PhotosPickerItem, index: Int, maxBytes: Int64) async -> VideoLoadResult {
        guard let picked = try? await item.loadTransferable(type: PickedMovie.self) else {
            return .failed
        }
        let size = (try? picked.url.resourceValues(forKeys: [.fileSizeKey]).fileSize).map(Int64.init) ?? 0
        guard size > 0 else {
            try? FileManager.default.removeItem(at: picked.url)
            return .failed
        }
        guard size <= maxBytes else {
            try? FileManager.default.removeItem(at: picked.url)
            return .tooLarge
        }
        let ext = Self.videoExtension(url: picked.url, contentTypes: item.supportedContentTypes)
        let name = Self.videoDisplayName(original: picked.originalFilename, ext: ext, fallbackIndex: index)
        let mime = UTType(filenameExtension: ext)?.preferredMIMEType
            ?? item.supportedContentTypes.first(where: { $0.conforms(to: .movie) || $0.conforms(to: .video) })?.preferredMIMEType
            ?? "video/quicktime"
        let thumbnail = await Self.videoThumbnailJPEG(for: picked.url)
        return .loaded(ComposerAttachment(
            id: UUID(),
            name: name,
            mimeType: mime,
            data: Data(),
            fileURL: picked.url,
            byteSize: size,
            thumbnailData: thumbnail,
            isTemporaryFile: true
        ))
    }

    private nonisolated static func videoExtension(url: URL, contentTypes: [UTType]) -> String {
        let urlExt = url.pathExtension.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        if !urlExt.isEmpty { return urlExt }
        if let typeExt = contentTypes.first(where: { $0.conforms(to: .movie) || $0.conforms(to: .video) })?.preferredFilenameExtension,
           !typeExt.isEmpty {
            return typeExt.lowercased()
        }
        return "mov"
    }

    private nonisolated static func videoDisplayName(original: String, ext: String, fallbackIndex: Int) -> String {
        let stem = URL(fileURLWithPath: original).deletingPathExtension().lastPathComponent
            .trimmingCharacters(in: .whitespacesAndNewlines)
        if stem.isEmpty || UUID(uuidString: stem) != nil {
            return "视频 \(fallbackIndex).\(ext)"
        }
        return "\(stem).\(ext)"
    }

    private nonisolated static func videoThumbnailJPEG(for url: URL) async -> Data? {
        let asset = AVURLAsset(url: url)
        let generator = AVAssetImageGenerator(asset: asset)
        generator.appliesPreferredTrackTransform = true
        generator.maximumSize = CGSize(width: 240, height: 240)
        guard let result = try? await generator.image(at: .zero) else { return nil }
        return UIImage(cgImage: result.image).jpegData(compressionQuality: 0.7)
    }

    private nonisolated static func downscaledJPEG(_ raw: Data) -> Data? {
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
}

private extension JSONValue { var messageID: String { self["id"]?.string ?? "" } }

/// A prompt whose admission is still being confirmed. It mirrors the user
/// bubble so the phone never looks like it dropped the message while waiting.
@MainActor
private struct OutboxView: View {
    let item: OutboxPrompt
    let retry: () -> Void
    let reconcile: () -> Void
    let dismiss: () -> Void

    var body: some View {
        HStack(alignment: .bottom) {
            Spacer(minLength: 56)
            VStack(alignment: .trailing, spacing: 4) {
                Text(item.text)
                    .foregroundStyle(.white)
                    .fixedSize(horizontal: false, vertical: true)
                    .modifier(UserBubbleBackground(isLong: item.text.count > 600, verticalPadding: 12))
                HStack(spacing: 8) {
                    switch item.status {
                    case .sending:
                        if let detail = item.detail {
                            ProgressView().controlSize(.mini)
                            Text(detail).lineLimit(1)
                        } else if item.queued {
                            ProgressView().controlSize(.mini)
                            Text("排队中…")
                        }
                    case .accepted:
                        EmptyView()
                    case .failed:
                        Image(systemName: "exclamationmark.circle.fill").foregroundStyle(.red)
                        Text("发送失败").foregroundStyle(.red)
                        if item.retryable { Button("重试", action: retry).buttonStyle(.borderless) }
                        Button("删除", role: .destructive, action: dismiss).buttonStyle(.borderless)
                    case .uncertain:
                        Image(systemName: "questionmark.circle.fill").foregroundStyle(.orange)
                        Text("结果待核对").foregroundStyle(.orange)
                        Button("核对", action: reconcile).buttonStyle(.borderless)
                        Button("删除", role: .destructive, action: dismiss).buttonStyle(.borderless)
                    }
                }
                .font(.caption)
                if item.status != .sending && item.status != .accepted, let detail = item.detail {
                    Text(detail).font(.caption2).foregroundStyle(.secondary)
                        .lineLimit(2).multilineTextAlignment(.trailing)
                }
            }
        }
        .accessibilityElement(children: .combine)
        .accessibilityIdentifier("outbox-\(item.id.uuidString)")
    }
}

@MainActor
private struct MessageView: View, Equatable {
    let sessionID: String
    let message: JSONValue
    var animateStreaming: Bool = false
    var isInlineSelecting: Bool = false
    var inlineTapPoint: CGPoint? = nil
    var client: HostClient? = nil
    var onPreviewFile: ((RemoteDownloadedFile) -> Void)? = nil
    var onBeginInlineSelect: ((CGPoint) -> Void)? = nil
    var onEndInlineSelect: (() -> Void)? = nil
    var onAskAboutSelection: ((String) -> Void)? = nil
    var onRevealTick: (() -> Void)? = nil
    var onRevealComplete: (() -> Void)? = nil
    @State private var copied = false
    @State private var selectingText = false

    nonisolated static func == (lhs: Self, rhs: Self) -> Bool {
        lhs.sessionID == rhs.sessionID
            && lhs.message == rhs.message
            && lhs.animateStreaming == rhs.animateStreaming
            && lhs.isInlineSelecting == rhs.isInlineSelecting
            && lhs.inlineTapPoint == rhs.inlineTapPoint
    }

    var body: some View {
        Group {
            if message["type"]?.string == "user" {
                let sentRefs = extractSentAttachmentRefs(from: userText)
                let cleanedText = client != nil ? stripSentAttachmentTags(from: userText) : userText
                let hasInlineAttachments = !(message["attachments"]?.array?.isEmpty ?? true)
                VStack(alignment: .trailing, spacing: 6) {
                    if !sentRefs.isEmpty, let client, let onPreviewFile {
                        let imageRefs = sentRefs.filter { isSentImageFilePath($0.path) }
                        let otherRefs = sentRefs.filter { !isSentImageFilePath($0.path) }
                        if !imageRefs.isEmpty {
                            HStack(alignment: .bottom) {
                                Spacer(minLength: 56)
                                RemoteSentImageStrip(
                                    references: imageRefs,
                                    client: client,
                                    onPreview: onPreviewFile
                                )
                            }
                        }
                        if !otherRefs.isEmpty {
                            HStack(alignment: .bottom) {
                                Spacer(minLength: 56)
                                RemoteFileCardList(
                                    references: otherRefs,
                                    client: client,
                                    onPreview: onPreviewFile
                                )
                            }
                        }
                    }
                    if !cleanedText.isEmpty || hasInlineAttachments {
                        VStack(alignment: .trailing, spacing: 4) {
                            HStack(alignment: .bottom) {
                                Spacer(minLength: 56)
                                Group {
                                    if isInlineSelecting, !cleanedText.isEmpty {
                                        InlineSelectableTextView(
                                            text: cleanedText,
                                            font: .preferredFont(forTextStyle: .body),
                                            scalesWithDynamicType: true,
                                            textColor: .white,
                                            tintColor: .white,
                                            renderMarkdown: false,
                                            initialTapPoint: inlineTapPoint,
                                            onAskAboutSelection: onAskAboutSelection,
                                            onDismissOutside: onEndInlineSelect
                                        )
                                        .fixedSize(horizontal: false, vertical: true)
                                    } else {
                                        userContent(displayText: cleanedText)
                                            .foregroundStyle(.white)
                                    }
                                }
                                .contentShape(Rectangle())
                                .onTapGesture(count: 2) { location in
                                    if !isInlineSelecting, !cleanedText.isEmpty {
                                        onBeginInlineSelect?(location)
                                    }
                                }
                                .modifier(UserBubbleBackground(isLong: cleanedText.count > 600, verticalPadding: 12))
                            }
                        }
                    }
                }
            } else if isLiveOnly {
                if let label = liveActivity {
                    HStack(alignment: .top, spacing: 0) {
                        HStack(alignment: .center, spacing: 8) {
                            TypingDotsView()
                            Text(label)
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
                }
            } else {
                VStack(alignment: .leading, spacing: 6) {
                    HStack(alignment: .top, spacing: 0) {
                        Group {
                            if !isRunning && !isTerminalScreenMessage && !plainText.isEmpty && LocalMarkdown.canRenderNatively(plainText) {
                                InlineSelectableTextView(
                                    text: plainText,
                                    font: .systemFont(ofSize: 16),
                                    scalesWithDynamicType: false,
                                    textColor: .label,
                                    tintColor: .systemBlue,
                                    renderMarkdown: true,
                                    passiveAlwaysSelectable: true,
                                    onOpenFileURL: { url in
                                        guard let client, let onPreviewFile else { return }
                                        let remotePath = url.path
                                        guard !remotePath.isEmpty else { return }
                                        if let cached = client.cachedDownloadedFile(path: remotePath) {
                                            onPreviewFile(cached)
                                            return
                                        }
                                        Task {
                                            if let downloaded = try? await client.downloadRemoteFileToTemp(path: remotePath, onProgress: { _ in }) {
                                                onPreviewFile(downloaded)
                                            }
                                        }
                                    },
                                    onAskAboutSelection: onAskAboutSelection
                                )
                                .fixedSize(horizontal: false, vertical: true)
                            } else if isInlineSelecting, !plainText.isEmpty {
                                InlineSelectableTextView(
                                    text: plainText,
                                    font: .systemFont(ofSize: 16),
                                    scalesWithDynamicType: false,
                                    textColor: .label,
                                    tintColor: .systemBlue,
                                    renderMarkdown: true,
                                    passiveAlwaysSelectable: false,
                                    initialTapPoint: inlineTapPoint,
                                    onAskAboutSelection: onAskAboutSelection,
                                    onDismissOutside: onEndInlineSelect
                                )
                                .fixedSize(horizontal: false, vertical: true)
                            } else {
                                content
                                    .environment(\.openURL, OpenURLAction { url in
                                        guard url.scheme?.lowercased() == "file",
                                              let client, let onPreviewFile else {
                                            return .systemAction
                                        }
                                        let remotePath = url.path
                                        guard !remotePath.isEmpty else { return .handled }
                                        if let cached = client.cachedDownloadedFile(path: remotePath) {
                                            onPreviewFile(cached)
                                            return .handled
                                        }
                                        Task {
                                            if let downloaded = try? await client.downloadRemoteFileToTemp(path: remotePath, onProgress: { _ in }) {
                                                onPreviewFile(downloaded)
                                            }
                                        }
                                        return .handled
                                    })
                            }
                        }
                        .contentShape(Rectangle())
                        .onTapGesture(count: 2) { location in
                            if !isInlineSelecting,
                               !plainText.isEmpty,
                               (isRunning || isTerminalScreenMessage || !LocalMarkdown.canRenderNatively(plainText)) {
                                onBeginInlineSelect?(location)
                            }
                        }
                        .modifier(
                            AssistantBubbleBackground(
                                isLong: plainText.count > 600
                            )
                        )
                        Spacer(minLength: isTerminalScreenMessage ? 8 : 40)
                    }
                    if message["type"]?.string == "assistant", !isRunning, let client, let onPreviewFile {
                        let fileRefs = extractRemoteFileReferences(from: plainText, message: message)
                        if !fileRefs.isEmpty {
                            HStack(alignment: .top, spacing: 0) {
                                RemoteFileCardList(
                                    references: fileRefs,
                                    client: client,
                                    onPreview: onPreviewFile
                                )
                                .padding(.leading, 8)
                                Spacer(minLength: 40)
                            }
                        }
                    }
                    if !isRunning && !plainText.isEmpty {
                        HStack(spacing: 14) {
                            Button {
                                UIPasteboard.general.string = plainText
                                copied = true
                                Task {
                                    try? await Task.sleep(for: .seconds(1.5))
                                    copied = false
                                }
                            } label: {
                                Label(copied ? "已复制" : "复制", systemImage: copied ? "checkmark" : "doc.on.doc")
                            }
                            .buttonStyle(.borderless)
                            Button {
                                selectingText = true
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
        .contextMenu {
            Button { UIPasteboard.general.string = plainText } label: {
                Label("复制", systemImage: "doc.on.doc")
            }
            .disabled(plainText.isEmpty)
            Button { selectingText = true } label: {
                Label("选择文本", systemImage: "text.cursor")
            }
            .disabled(plainText.isEmpty)
        }
        .sheet(isPresented: $selectingText) {
            SelectableTextSheet(text: plainText)
        }
        .onChange(of: isRunning) { _, running in
            if !running, animateStreaming, allTextPartsRevealed {
                onRevealComplete?()
            }
        }
    }

    private var allTextPartsRevealed: Bool {
        let parts = message["content"]?.array ?? []
        return parts.enumerated().allSatisfy { partIndex, part in
            guard part["type"]?.string == "text",
                  let text = part["text"]?.string,
                  !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else {
                return true
            }
            let partKey = part["id"]?.string ?? "\(partIndex)"
            let revealKey = "remote:\(sessionID):\(message.messageID):\(partKey)"
            return (StreamingRevealStore.shared.revealedCount(for: revealKey) ?? 0) >= text.count
        }
    }

    private var isRunning: Bool { Self.isRunning(message) }
    private var liveActivity: String? { Self.liveActivityLabel(message) }
    private var isLiveOnly: Bool { isRunning && !Self.hasFinalContent(message) }

    nonisolated static func isVisible(_ message: JSONValue) -> Bool {
        guard message["type"]?.string == "assistant" else { return true }
        if isRunning(message) {
            return hasFinalContent(message) || liveActivityLabel(message) != nil
        }
        return hasFinalContent(message)
    }

    nonisolated static func isRunning(_ message: JSONValue) -> Bool {
        guard message["type"]?.string == "assistant" else { return false }
        if message["time"]?["completed"] == nil { return true }
        return (message["content"]?.array ?? []).contains { part in
            part["type"]?.string == "tool" && ["pending", "running"].contains(part["state"]?["status"]?.string ?? "")
        }
    }

    nonisolated static func hasFinalContent(_ message: JSONValue) -> Bool {
        if let text = message["text"]?.string, !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty { return true }
        if let summary = message["summary"]?.string, !summary.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty { return true }
        if let attachments = message["attachments"]?.array, !attachments.isEmpty { return true }
        if message["error"] != nil { return true }
        for part in message["content"]?.array ?? [] {
            let type = part["type"]?.string ?? ""
            if type == "text", let text = part["text"]?.string, !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                return true
            }
            if type == "tool", part["state"]?["status"]?.string == "error" {
                return true
            }
        }
        return false
    }

    nonisolated static func liveActivityLabel(_ message: JSONValue) -> String? {
        guard isRunning(message) else { return nil }
        let parts = message["content"]?.array ?? []
        if let tool = parts.last(where: { part in
            part["type"]?.string == "tool" && ["pending", "running"].contains(part["state"]?["status"]?.string ?? "")
        }) {
            return describeTool(tool["name"]?.string ?? "")
        }
        if let reasoning = parts.last(where: { part in
            part["type"]?.string == "reasoning"
                && !(part["text"]?.string?.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ?? true)
        }), let raw = reasoning["text"]?.string {
            let first = raw.split(whereSeparator: \.isNewline)
                .map { String($0).trimmingCharacters(in: .whitespaces) }
                .first { !$0.isEmpty } ?? ""
            if !first.isEmpty {
                return first.count > 64 ? String(first.prefix(61)) + "…" : first
            }
        }
        return hasFinalContent(message) ? nil : "正在思考…"
    }

    private nonisolated static func describeTool(_ name: String) -> String {
        let lower = name.lowercased()
        if lower.contains("read") || lower.contains("grep") || lower.contains("glob") || lower.contains("find") || lower.contains("search") {
            return "正在查找代码…"
        }
        if lower.contains("edit") || lower.contains("write") || lower.contains("patch") {
            return "正在修改文件…"
        }
        if lower.contains("bash") || lower.contains("command") || lower.contains("shell") || lower.contains("exec") {
            return "正在执行命令…"
        }
        return name.isEmpty ? "正在处理中…" : "正在调用 \(name)…"
    }

    private var plainText: String {
        if message["type"]?.string == "user" {
            let cleaned = stripSentAttachmentTags(from: userText)
            return cleaned.isEmpty ? userText : cleaned
        }
        let parts = [message["text"]?.string, message["summary"]?.string, message["command"]?.string,
                     message["output"]?.string]
            + (message["content"]?.array ?? []).compactMap { part in
                part["type"]?.string == "text" ? part["text"]?.string : nil
            }
        return parts.compactMap { $0 }.joined(separator: "\n")
    }

    private var userText: String {
        if let direct = message["text"]?.string, !direct.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            return direct
        }
        return (message["content"]?.array ?? [])
            .compactMap { $0["text"]?.string }
            .joined(separator: "\n")
    }

    @ViewBuilder
    private func userContent(displayText: String) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            if let attachments = message["attachments"]?.array, !attachments.isEmpty {
                AttachmentStrip(attachments: attachments)
            }
            if !displayText.isEmpty {
                Text(displayText)
                    .foregroundStyle(.white)
                    .textSelection(.enabled)
            }
        }
    }

    private var isTerminalScreenMessage: Bool {
        message.messageID.hasPrefix("mtty_screen_")
            || (message["content"]?.array ?? []).contains { $0["id"]?.string == "screen" }
    }

    private var content: some View {
        VStack(alignment: .leading, spacing: 8) {
            if let attachments = message["attachments"]?.array, !attachments.isEmpty {
                AttachmentStrip(attachments: attachments)
            }
            if let text = message["text"]?.string { Text(text).textSelection(.enabled) }
            if let summary = message["summary"]?.string { LocalMarkdown(text: summary) }
            ForEach(Array((message["content"]?.array ?? []).enumerated()), id: \.offset) { partIndex, part in
                let type = part["type"]?.string ?? ""
                if type == "text", let text = part["text"]?.string, !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                    let partKey = part["id"]?.string ?? "\(partIndex)"
                    let isTerminalPart = message.messageID.hasPrefix("mtty_screen_") || part["id"]?.string == "screen"
                    if isTerminalPart {
                        if text.hasPrefix("已进入 mtty 终端") {
                            Text(text)
                                .font(.subheadline)
                                .foregroundStyle(.primary)
                                .textSelection(.enabled)
                        } else {
                            ScrollView(.horizontal, showsIndicators: true) {
                                Text(text)
                                    .font(.system(size: 12, design: .monospaced))
                                    .foregroundStyle(.primary)
                                    .textSelection(.enabled)
                                    .fixedSize(horizontal: true, vertical: false)
                            }
                        }
                    } else {
                        StreamingMarkdown(
                            revealKey: "remote:\(sessionID):\(message.messageID):\(partKey)",
                            text: text,
                            animate: animateStreaming,
                            onTick: onRevealTick,
                            onComplete: {
                                if !isRunning {
                                    onRevealComplete?()
                                }
                            }
                        )
                    }
                } else if type == "tool", part["state"]?["status"]?.string == "error" {
                    ToolPartView(part: part)
                }
            }
            if isRunning, let label = liveActivity {
                HStack(spacing: 8) {
                    TypingDotsView()
                    Text(label).font(.caption).foregroundStyle(.secondary).lineLimit(2)
                }
                .padding(.top, 2)
            }
            if let command = message["command"]?.string {
                DisclosureGroup { ExpandingText(text: command) } label: {
                    Label("命令", systemImage: "terminal").font(.footnote.weight(.medium))
                }.accentColor(.secondary)
            }
            if let output = message["output"]?.string {
                DisclosureGroup { ExpandingText(text: output) } label: {
                    Label("输出", systemImage: "text.quote").font(.footnote.weight(.medium))
                }.accentColor(.secondary)
            }
            if ["agent-switched", "model-switched"].contains(message["type"]?.string ?? "") {
                Text(message["agent"]?.string ?? message["model"]?.formatted ?? "").font(.footnote).foregroundStyle(.secondary).textSelection(.enabled)
            }
            if message["type"]?.string == "assistant", !isRunning { AssistantMetrics(message: message) }
            if let error = message["error"] { Text(error.formatted).font(.footnote).foregroundStyle(.red) }
        }
    }
}

@MainActor
struct SendFloatModifier: ViewModifier {
    let enabled: Bool
    var onAppeared: (() -> Void)? = nil
    @State private var appeared: Bool

    init(enabled: Bool, onAppeared: (() -> Void)? = nil) {
        self.enabled = enabled
        self.onAppeared = onAppeared
        _appeared = State(initialValue: !enabled)
    }

    func body(content: Content) -> some View {
        content
            .offset(y: appeared ? 0 : 28)
            .scaleEffect(appeared ? 1 : 0.86, anchor: .bottomTrailing)
            .opacity(appeared ? 1 : 0)
            .onAppear {
                guard enabled, !appeared else { return }
                withAnimation(.spring(response: 0.36, dampingFraction: 0.82)) {
                    appeared = true
                }
                onAppeared?()
            }
    }
}

/// Persists per-message reveal progress outside `LazyVStack` row `@State`, so
/// scrolling off-screen and back never replays the typewriter animation for
/// content that has already been revealed once.
@MainActor
final class StreamingRevealStore {
    static let shared = StreamingRevealStore()

    private var revealedCounts: [String: Int] = [:]
    private var order: [String] = []
    private let capacity = 2048

    func revealedCount(for key: String) -> Int? {
        revealedCounts[key]
    }

    func record(count: Int, for key: String) {
        let clamped = max(0, count)
        if let existing = revealedCounts[key] {
            if clamped > existing {
                revealedCounts[key] = clamped
            }
            return
        }
        revealedCounts[key] = clamped
        order.append(key)
        if order.count > capacity {
            let overflow = order.count - capacity
            for evicted in order.prefix(overflow) {
                revealedCounts.removeValue(forKey: evicted)
            }
            order.removeFirst(overflow)
        }
    }

    func initialCount(for key: String, textCount: Int, animate: Bool) -> Int {
        guard animate else {
            record(count: textCount, for: key)
            return textCount
        }
        if let recorded = revealedCounts[key] {
            return min(recorded, textCount)
        }
        return 0
    }
}

@MainActor
struct StreamingMarkdown: View {
    let revealKey: String
    let text: String
    let animate: Bool
    var onTick: (() -> Void)? = nil
    var onComplete: (() -> Void)? = nil
    @State private var revealedCount: Int
    @State private var task: Task<Void, Never>?

    init(
        revealKey: String,
        text: String,
        animate: Bool,
        onTick: (() -> Void)? = nil,
        onComplete: (() -> Void)? = nil
    ) {
        self.revealKey = revealKey
        self.text = text
        self.animate = animate
        self.onTick = onTick
        self.onComplete = onComplete
        _revealedCount = State(
            initialValue: StreamingRevealStore.shared.initialCount(
                for: revealKey,
                textCount: text.count,
                animate: animate
            )
        )
    }

    var body: some View {
        let revealing = animate && revealedCount < text.count
        let shown = !revealing
            ? text
            : String(text.prefix(revealedCount))
        LocalMarkdown(text: shown, isStreaming: revealing)
            .equatable()
            .onAppear {
                if let recorded = StreamingRevealStore.shared.revealedCount(for: revealKey) {
                    revealedCount = max(revealedCount, min(recorded, text.count))
                }
                syncReveal()
            }
            .onChange(of: revealKey) { _, nextKey in
                task?.cancel()
                task = nil
                revealedCount = StreamingRevealStore.shared.initialCount(
                    for: nextKey,
                    textCount: text.count,
                    animate: animate
                )
                syncReveal()
            }
            .onChange(of: text) { _, _ in syncReveal() }
            .onChange(of: animate) { _, next in
                if !next {
                    task?.cancel()
                    task = nil
                    revealedCount = text.count
                    StreamingRevealStore.shared.record(count: text.count, for: revealKey)
                } else {
                    syncReveal()
                }
            }
            .onDisappear {
                task?.cancel()
                task = nil
                StreamingRevealStore.shared.record(count: text.count, for: revealKey)
            }
    }

    private func syncReveal() {
        guard animate else {
            task?.cancel()
            task = nil
            revealedCount = text.count
            StreamingRevealStore.shared.record(count: text.count, for: revealKey)
            return
        }
        if revealedCount > text.count { revealedCount = text.count }
        if let recorded = StreamingRevealStore.shared.revealedCount(for: revealKey) {
            let clamped = min(recorded, text.count)
            if clamped > revealedCount {
                revealedCount = clamped
            }
        }
        guard revealedCount < text.count else {
            StreamingRevealStore.shared.record(count: text.count, for: revealKey)
            onComplete?()
            return
        }
        guard task == nil else { return }
        let key = revealKey
        task = Task { @MainActor in
            defer { task = nil }
            var tickCount = 0
            while !Task.isCancelled && revealedCount < text.count {
                let remaining = text.count - revealedCount
                let step: Int
                if remaining <= 24 {
                    step = 2
                } else if remaining <= 120 {
                    step = 5
                } else {
                    step = max(8, remaining / 12)
                }
                revealedCount = min(text.count, revealedCount + step)
                StreamingRevealStore.shared.record(count: revealedCount, for: key)
                tickCount += 1
                if tickCount % 5 == 0 { onTick?() }
                try? await Task.sleep(for: .milliseconds(50))
            }
            if !Task.isCancelled {
                StreamingRevealStore.shared.record(count: revealedCount, for: key)
                onTick?()
                if revealedCount >= text.count {
                    onComplete?()
                }
            }
        }
    }
}

@MainActor
struct TypingDotsView: View {
    var body: some View {
        TimelineView(.periodic(from: .now, by: 0.35)) { context in
            let tick = Int(context.date.timeIntervalSinceReferenceDate / 0.35) % 3
            HStack(spacing: 4) {
                ForEach(0..<3, id: \.self) { index in
                    Circle()
                        .fill(Color.secondary.opacity(index == tick ? 0.9 : 0.3))
                        .frame(width: 6, height: 6)
                }
            }
        }
        .accessibilityHidden(true)
    }
}

/// A tool call is context, not content: one line with its live status and
/// duration, expandable for the full input/result.
@MainActor
private struct AttachmentStrip: View {
    let attachments: [JSONValue]

    var body: some View {
        ScrollView(.horizontal, showsIndicators: false) {
            HStack(spacing: 8) {
                ForEach(Array(attachments.enumerated()), id: \.offset) { _, attachment in
                    if let encoded = attachment["data"]?.string,
                       let data = Data(base64Encoded: encoded),
                       let image = UIImage(data: data) {
                        Image(uiImage: image)
                            .resizable().scaledToFill()
                            .frame(width: 96, height: 96)
                            .clipShape(RoundedRectangle(cornerRadius: 10))
                            .accessibilityLabel(attachment["name"]?.string ?? "图片")
                    } else if let name = attachment["name"]?.string {
                        let isVideo = attachment["mimeType"]?.string?.hasPrefix("video/") == true
                        Label(name, systemImage: isVideo ? "video" : "doc")
                            .font(.footnote)
                    }
                }
            }
        }
    }
}

@MainActor
private struct ToolPartView: View {
    let part: JSONValue
    @State private var expanded = false

    private var state: JSONValue? { part["state"] }
    private var status: String { state?["status"]?.string ?? "pending" }
    private var name: String { part["name"]?.string ?? part["type"]?.string ?? "工具" }
    private var tint: Color {
        switch status {
        case "running": return .blue
        case "error": return .red
        case "completed": return .green
        default: return .secondary
        }
    }
    private var icon: String {
        switch status {
        case "running": return "arrow.triangle.2.circlepath"
        case "error": return "xmark.octagon.fill"
        case "completed": return "checkmark.circle.fill"
        default: return "clock"
        }
    }
    private var duration: String? {
        guard let ran = part["time"]?["ran"]?.number,
              let completed = part["time"]?["completed"]?.number,
              completed >= ran else { return nil }
        let milliseconds = completed - ran
        return milliseconds >= 1000
            ? String(format: "%.1fs", milliseconds / 1000)
            : String(format: "%.0fms", milliseconds)
    }
    private var detail: String {
        if let error = state?["error"]?.formatted, !error.isEmpty { return error }
        if let content = state?["content"]?.array, !content.isEmpty {
            return content.map(\.formatted).joined(separator: "\n")
        }
        return part.formatted
    }

    var body: some View {
        DisclosureGroup(isExpanded: $expanded) {
            ExpandingText(text: detail)
        } label: {
            HStack(spacing: 6) {
                Image(systemName: icon).foregroundStyle(tint)
                Text(name).lineLimit(1)
                if let duration { Text(duration).foregroundStyle(.secondary) }
                Spacer(minLength: 0)
                if status == "error" { Text("失败").foregroundStyle(.red) }
            }
            .font(.footnote.weight(.medium))
        }
        .accentColor(.secondary)
        .padding(6)
        .background(tint.opacity(status == "error" ? 0.08 : 0), in: RoundedRectangle(cornerRadius: 8))
    }
}

@MainActor
private struct AssistantMetrics: View {
    let message: JSONValue

    private var tokens: JSONValue? { message["tokens"] }
    private var total: Int {
        ["input", "output", "reasoning"].reduce(0) { $0 + Int(tokens?[$1]?.number ?? 0) }
    }
    private var cost: Double? { message["cost"]?.number }
    private var ttft: Double? { message["ttft"]?.number }

    var body: some View {
        if total > 0 || cost != nil || ttft != nil {
            HStack(spacing: 10) {
                if let cost { Text(String(format: "$%.3f", cost)) }
                if total > 0 { Text(compact(total) + " tokens") }
                if let ttft, ttft > 0 { Text(String(format: "首字 %.1fs", ttft / 1000)) }
            }
            .font(.caption2)
            .foregroundStyle(.secondary)
            .accessibilityElement(children: .combine)
            .accessibilityLabel("用量：\(accessibilitySummary)")
        }
    }

    private func compact(_ value: Int) -> String {
        value >= 1000 ? String(format: "%.1fk", Double(value) / 1000) : "\(value)"
    }

    private var accessibilitySummary: String {
        var parts: [String] = []
        if let cost { parts.append(String(format: "成本 %.3f 美元", cost)) }
        if total > 0 { parts.append("\(total) 个 token") }
        if let ttft, ttft > 0 { parts.append(String(format: "首字 %.1f 秒", ttft / 1000)) }
        return parts.joined(separator: "，")
    }
}

/// Caps oversized tool output in the view: collapsed by default with an expand
/// action, so one huge read or shell result cannot stall layout.
@MainActor
private struct ExpandingText: View {
    let text: String
    var font: Font = .system(.footnote, design: .monospaced)
    @State private var expanded = false

    private static let limit = 20_000

    var body: some View {
        let truncated = !expanded && text.count > Self.limit
        VStack(alignment: .leading, spacing: 6) {
            Text(truncated ? String(text.prefix(Self.limit)) + "\n…" : text)
                .font(font).textSelection(.enabled)
            if truncated {
                Button("展开全部（\(text.count) 字符）") { expanded = true }
                    .font(.footnote)
            }
        }
    }
}

/// Renders the structured file diff line by line instead of one monospaced
/// Text, so a large change set stays scrollable.
@MainActor
private struct DiffView: View {
    let diff: JSONValue
    @State private var expanded: Set<Int> = []

    private struct FileChange: Identifiable {
        let id: Int
        let name: String
        let patch: String
        let additions: Int
        let deletions: Int
    }

    private static let lineLimit = 2000

    private var files: [FileChange] {
        (diff["data"]?.array ?? []).enumerated().map { index, value in
            let patch = value["patch"]?.string ?? ""
            let lines = patch.split(separator: "\n", omittingEmptySubsequences: false)
            return FileChange(
                id: index,
                name: value["file"]?.string ?? "文件 \(index + 1)",
                patch: patch,
                additions: lines.filter { $0.hasPrefix("+") && !$0.hasPrefix("+++") }.count,
                deletions: lines.filter { $0.hasPrefix("-") && !$0.hasPrefix("---") }.count
            )
        }
    }

    var body: some View {
        LazyVStack(alignment: .leading, spacing: 10) {
            if files.isEmpty {
                Text("没有文件变化").font(.footnote).foregroundStyle(.secondary)
            }
            ForEach(files) { file in
                DisclosureGroup(isExpanded: binding(file.id)) {
                    let lines = Array(file.patch.split(separator: "\n", omittingEmptySubsequences: false)
                        .prefix(Self.lineLimit))
                    if lines.isEmpty {
                        Text("无文本差异").font(.footnote).foregroundStyle(.secondary)
                    }
                    ForEach(Array(lines.enumerated()), id: \.offset) { _, line in
                        Text(String(line))
                            .font(.system(size: 11, design: .monospaced))
                            .foregroundStyle(color(line) ?? .primary)
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .textSelection(.enabled)
                    }
                    if file.patch.split(separator: "\n", omittingEmptySubsequences: false).count > Self.lineLimit {
                        Text("仅显示前 \(Self.lineLimit) 行").font(.caption2).foregroundStyle(.secondary)
                    }
                } label: {
                    VStack(alignment: .leading, spacing: 3) {
                        Text(file.name)
                            .font(.system(.footnote, design: .monospaced))
                            .lineLimit(2)
                        HStack(spacing: 8) {
                            Text("+\(file.additions)").foregroundStyle(.green)
                            Text("-\(file.deletions)").foregroundStyle(.red)
                            Spacer()
                            Text("\(file.additions + file.deletions) 行变化").foregroundStyle(.secondary)
                        }
                        .font(.caption2)
                    }
                }
            }
        }
        .padding()
    }

    private func binding(_ id: Int) -> Binding<Bool> {
        Binding(
            get: { expanded.contains(id) },
            set: { open in
                if open { expanded.insert(id) } else { expanded.remove(id) }
            }
        )
    }

    private func color(_ line: Substring) -> Color? {
        if line.hasPrefix("+++") || line.hasPrefix("---") { return .secondary }
        if line.hasPrefix("@@") { return .blue }
        if line.hasPrefix("+") { return .green }
        if line.hasPrefix("-") { return .red }
        return nil
    }
}

/// Searches the loaded timeline and jumps to the tapped message. The scan runs
/// off the main actor: a 10k-message transcript must not hitch the sheet.
@MainActor
private struct MessageSearchView: View {
    let messages: [JSONValue]
    let onSelect: (String) -> Void
    @Environment(\.dismiss) private var dismiss
    @State private var query = ""
    @State private var matches: [Match] = []
    @State private var searching = false

    private struct Match: Identifiable, Sendable {
        let id: String
        let snippet: String
    }

    nonisolated private static let resultLimit = 200

    var body: some View {
        NavigationStack {
            List {
                Section {
                    ForEach(matches) { match in
                        Button {
                            onSelect(match.id)
                            dismiss()
                        } label: {
                            Text(match.snippet).font(.footnote).lineLimit(3)
                        }.buttonStyle(.plain)
                    }
                } header: {
                    if searching {
                        ProgressView("正在搜索…")
                    } else if query.count >= 2 {
                        Text(matches.count >= Self.resultLimit
                             ? "前 \(Self.resultLimit) 条结果"
                             : "\(matches.count) 条结果")
                    }
                }
            }
            .overlay {
                if !searching, !query.isEmpty, matches.isEmpty {
                    ContentUnavailableView.search(text: query)
                }
            }
            .navigationTitle("搜索消息")
            .toolbar { ToolbarItem(placement: .cancellationAction) { Button("关闭") { dismiss() } } }
            .searchable(text: $query, prompt: "在会话中搜索")
            .task(id: query) {
                let term = query
                guard term.count >= 2 else {
                    matches = []
                    searching = false
                    return
                }
                searching = true
                try? await Task.sleep(for: .milliseconds(250))
                guard !Task.isCancelled else { return }
                let found = await Task.detached(priority: .userInitiated) {
                    Self.find(term, in: messages)
                }.value
                guard !Task.isCancelled else { return }
                matches = found
                searching = false
            }
        }
    }

    nonisolated private static func find(_ query: String, in messages: [JSONValue]) -> [Match] {
        var found: [Match] = []
        for message in messages {
            guard let id = message["id"]?.string, !id.isEmpty,
                  let text = searchableText(message),
                  let range = text.range(of: query, options: [.caseInsensitive, .diacriticInsensitive])
            else { continue }
            let start = text.index(range.lowerBound, offsetBy: -40, limitedBy: text.startIndex) ?? text.startIndex
            let end = text.index(range.upperBound, offsetBy: 80, limitedBy: text.endIndex) ?? text.endIndex
            found.append(Match(id: id, snippet: String(text[start..<end])))
            if found.count >= resultLimit { break }
        }
        return found
    }

    nonisolated private static func searchableText(_ message: JSONValue) -> String? {
        let parts = [message["text"]?.string, message["summary"]?.string, message["output"]?.string, message["command"]?.string]
            + (message["content"]?.array ?? []).compactMap { $0["text"]?.string }
        let joined = parts.compactMap { $0 }.joined(separator: "\n")
        return joined.isEmpty ? nil : joined
    }
}

@MainActor
private struct PendingView: View {
    @Bindable var client: HostClient
    @Bindable var session: RemoteSession
    var onOpenQuestion: ((QuestionPromptRequest) -> Void)? = nil
    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            ForEach(Array((session.pending["permissions"]?.array ?? []).enumerated()), id: \.offset) { _, request in
                if let id = request["id"]?.string ?? request["request_id"]?.string {
                    let actionLabel = request["action"]?.string ?? request["tool"]?.string ?? "权限请求"
                    let resourceLines: [String] = {
                        let list = (request["resources"]?.array ?? []).compactMap(\.string).filter { !$0.isEmpty }
                        if !list.isEmpty { return list }
                        if let single = request["resource"]?.string, !single.isEmpty { return [single] }
                        return []
                    }()
                    VStack(alignment: .leading, spacing: 8) {
                        Text(actionLabel).font(.headline)
                        if !resourceLines.isEmpty {
                            Text(resourceLines.joined(separator: "\n")).font(.footnote).textSelection(.enabled)
                        }
                        if client.record.grant.permissions.contains(.permissionReply) {
                            HStack(spacing: 8) {
                                reply("允许一次", id: id, value: "once")
                                reply("始终允许", id: id, value: "always")
                                reply("拒绝", id: id, value: "reject")
                            }
                            .disabled(!client.ready || client.sending(session.summary.id))
                        }
                    }.padding().background(.thinMaterial, in: RoundedRectangle(cornerRadius: 12))
                }
            }
            // Pending questions are surfaced via the single opaque bar above the composer
            // (`remotePendingQuestionBar`) + modal sheet, avoiding duplicate overlapping cards.
            if let data = session.pending["inputs"]?["data"]?.array, !data.isEmpty {
                DisclosureGroup("待处理输入（\(data.count)）") {
                    ForEach(Array(data.enumerated()), id: \.offset) { _, input in Text(input["prompt"]?["text"]?.string ?? input.formatted).font(.footnote) }
                }
            }
        }
    }
    private func reply(_ title: String, id: String, value: String) -> some View {
        Button(title) { Task { _ = await session.command(.permissionReply, kind: .permissionReply, payload: .object(["requestID": .string(id), "reply": .string(value)])) } }.buttonStyle(.bordered)
    }
}

@MainActor
private struct QuestionCardPreview: View {
    let request: QuestionPromptRequest
    let onOpen: () -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack(spacing: 8) {
                Image(systemName: "questionmark.circle.fill")
                    .font(.headline)
                    .foregroundStyle(Color.blue)
                Text("待回答的提问")
                    .font(.subheadline.weight(.semibold))
                Spacer()
                if request.questions.count > 1 {
                    Text("共 \(request.questions.count) 题")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                }
            }
            if let first = request.questions.first {
                Text(first.question)
                    .font(.subheadline)
                    .foregroundStyle(.primary)
                    .lineLimit(3)
            }
            Button {
                UIImpactFeedbackGenerator(style: .light).impactOccurred()
                onOpen()
            } label: {
                Text("弹出回答")
                    .font(.subheadline.weight(.semibold))
                    .foregroundStyle(.white)
                    .frame(maxWidth: .infinity)
                    .frame(height: 42)
                    .background(Color.blue, in: Capsule())
            }
            .buttonStyle(.plain)
        }
        .padding(14)
        .background(Color(uiColor: .secondarySystemGroupedBackground), in: RoundedRectangle(cornerRadius: 18, style: .continuous))
        .overlay(
            RoundedRectangle(cornerRadius: 18, style: .continuous)
                .strokeBorder(Color.blue.opacity(0.22), lineWidth: 0.75)
        )
    }
}

extension QuestionPromptRequest {
    static func from(_ value: JSONValue) -> QuestionPromptRequest? {
        let id = (value["id"]?.string ?? value["question_id"]?.string ?? "")
            .trimmingCharacters(in: .whitespacesAndNewlines)
        guard !id.isEmpty else { return nil }
        let rawQuestions = value["questions"]?.array ?? value["input"]?["questions"]?.array ?? []
        let items: [QuestionPromptItem] = rawQuestions.enumerated().compactMap { index, entry in
            let question = (entry["question"]?.string ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
            guard !question.isEmpty else { return nil }
            let header = entry["header"]?.string?.trimmingCharacters(in: .whitespacesAndNewlines)
            let multiSelect = entry["multiSelect"]?.bool ?? entry["is_multi_select"]?.bool ?? false
            let custom = entry["custom"]?.bool != false
            let options: [QuestionPromptOption] = (entry["options"]?.array ?? []).compactMap { opt in
                if let str = opt.string?.trimmingCharacters(in: .whitespacesAndNewlines), !str.isEmpty {
                    return QuestionPromptOption(label: str)
                }
                let label = (opt["label"]?.string ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
                guard !label.isEmpty else { return nil }
                let desc = opt["description"]?.string?.trimmingCharacters(in: .whitespacesAndNewlines)
                return QuestionPromptOption(label: label, description: desc?.isEmpty == true ? nil : desc)
            }
            return QuestionPromptItem(
                id: "\(id)_\(index)",
                question: question,
                header: header?.isEmpty == true ? nil : header,
                options: options,
                multiSelect: multiSelect,
                custom: custom
            )
        }
        guard !items.isEmpty else { return nil }
        return QuestionPromptRequest(id: id, questions: items)
    }
}

@MainActor
private struct RenameSessionView: View {
    @State private var value: String
    @Environment(\.dismiss) private var dismiss
    let save: (String) -> Void

    init(initialTitle: String, save: @escaping (String) -> Void) {
        _value = State(initialValue: initialTitle)
        self.save = save
    }

    var body: some View {
        NavigationStack {
            Form {
                TextField("会话名称", text: $value).accessibilityIdentifier("renameTitle")
            }
            .navigationTitle("重命名会话")
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("取消") { dismiss() } }
                ToolbarItem(placement: .confirmationAction) {
                    Button("保存") { save(value); dismiss() }
                        .disabled(value.isEmpty || value.utf16.count > 256)
                }
            }
        }.presentationDetents([.medium])
    }
}

private struct SessionSelectionSummary: Equatable, Sendable {
    let runtimeID: String
    let runtimeName: String
    let runtimeKind: String
    let currentAgent: String?
    let currentModelName: String?
    let currentVariant: String?

    var composerPlaceholder: String {
        switch runtimeID {
        case "agy": return "当前在 agy 中，输入消息…"
        case "claude": return "当前在 claude 中，输入消息…"
        case "codex": return "当前在 codex 中，输入消息…"
        case "gemini": return "当前在 gemini 中，输入消息…"
        case "terminal": return "当前在 mtty 终端内，输入命令或 agy / codex / miao 启动 AI"
        default: return "当前在 miao 中，输入消息…"
        }
    }

    var statusTitle: String {
        switch runtimeID {
        case "terminal": return "当前在 mtty 终端内"
        case "agy": return "当前在 agy 中"
        case "codex": return "当前在 codex 中"
        case "claude": return "当前在 claude 中"
        case "gemini": return "当前在 gemini 中"
        default: return "当前在 miao 中"
        }
    }

    var statusHint: String? {
        if runtimeID == "terminal" {
            return "输入 agy / codex / claude / miao 启动 AI"
        }
        if let model = currentModelName, !model.isEmpty {
            if let variant = currentVariant, !variant.isEmpty {
                return "\(model) · \(variant)"
            }
            return model
        }
        return nil
    }

    var statusIcon: String {
        switch runtimeID {
        case "terminal": return "terminal.fill"
        case "miao": return "bubble.left.and.text.bubble.right.fill"
        default: return "sparkles"
        }
    }

    var statusTint: Color {
        switch runtimeID {
        case "terminal": return .green
        case "agy": return .blue
        case "codex": return .purple
        case "claude": return .orange
        case "gemini": return .cyan
        default: return .accentColor
        }
    }

    var modelPillLabel: String {
        if let model = currentModelName, !model.isEmpty {
            if let variant = currentVariant, !variant.isEmpty {
                return "\(model) · \(variant)"
            }
            return model
        }
        if runtimeID == "terminal" { return "终端" }
        if !runtimeName.isEmpty, runtimeID != "miao" { return runtimeName }
        return "模型"
    }

    var modelPillIcon: String {
        runtimeID == "terminal" ? "terminal" : "cpu"
    }
}

@MainActor
private struct SessionSelectionView: View {
    let client: HostClient
    let session: RemoteSession
    var onUpdated: (() -> Void)? = nil
    @Environment(\.dismiss) private var dismiss
    @Environment(\.colorScheme) private var colorScheme
    @State private var choices: Choices?
    @State private var selectedProvider = ""
    @State private var selectedModelID = ""
    @State private var agent = ""
    @State private var variant = ""
    @State private var initialProvider = ""
    @State private var initialModelID = ""
    @State private var initialAgent = ""
    @State private var initialVariant = ""
    @State private var busy = false
    @State private var failure: String?

    private struct Choices: Decodable {
        struct Agent: Decodable {
            let id: String
            let label: String?
            let description: String?
        }
        struct Model: Decodable, Equatable {
            struct Variant: Decodable, Equatable { let id: String }
            let id: String
            let providerID: String
            let name: String
            let variants: [Variant]
        }
        struct RuntimeInfo: Decodable {
            let id: String
            let name: String
            let kind: String?
            let modeLabel: String?
            let modeDescription: String?
        }
        struct CurrentInfo: Decodable {
            let agent: String?
            let modelID: String?
            let modelName: String?
            let providerID: String?
            let variant: String?
        }
        let agents: [Agent]
        let models: [Model]
        let runtime: RuntimeInfo?
        let current: CurrentInfo?
    }

    private var isProviderEditable: Bool {
        guard let choices else { return false }
        let runtimeID = choices.runtime?.id ?? (session.summary.projectID == "mtty" ? "terminal" : "miao")
        return runtimeID == "miao" && availableProviders.count > 1
    }

    private var availableProviders: [String] {
        guard let choices else { return [] }
        var seen = Set<String>()
        var result: [String] = []
        for model in choices.models {
            let key = model.providerID.trimmingCharacters(in: .whitespacesAndNewlines)
            guard !key.isEmpty, seen.insert(key).inserted else { continue }
            result.append(key)
        }
        return result
    }

    private var fixedProviderName: String {
        guard let choices else { return "—" }
        let runtimeID = choices.runtime?.id ?? (session.summary.projectID == "mtty" ? "terminal" : "miao")
        switch runtimeID {
        case "agy": return "Antigravity"
        case "claude": return "Claude Code"
        case "codex": return "OpenAI Codex"
        case "gemini": return "Gemini CLI"
        case "terminal": return "终端 Shell"
        default:
            if let first = availableProviders.first, !first.isEmpty { return first }
            return choices.runtime?.name ?? "miao"
        }
    }

    private var filteredModels: [Choices.Model] {
        guard let choices else { return [] }
        let runtimeID = choices.runtime?.id ?? (session.summary.projectID == "mtty" ? "terminal" : "miao")
        guard runtimeID == "miao", !selectedProvider.isEmpty else { return choices.models }
        let matched = choices.models.filter { $0.providerID == selectedProvider }
        return matched.isEmpty ? choices.models : matched
    }

    private var selectedModel: Choices.Model? {
        guard !selectedModelID.isEmpty else { return nil }
        return filteredModels.first(where: { $0.id == selectedModelID })
            ?? choices?.models.first(where: { $0.id == selectedModelID })
    }

    private var hasPendingChanges: Bool {
        selectedModelID != initialModelID
            || variant != initialVariant
            || agent != initialAgent
    }

    private func variantDisplayName(_ raw: String) -> String {
        switch raw.lowercased() {
        case "": return "默认"
        case "low": return "低"
        case "medium": return "中"
        case "high": return "高"
        case "xhigh": return "极高"
        case "max": return "最大"
        default: return raw
        }
    }

    private func compactAgentLabel(_ item: Choices.Agent) -> String {
        switch item.id {
        case "build": return "执行 (build)"
        case "plan": return "规划 (plan)"
        case "skip-permissions": return "跳过权限 (skip)"
        case "auto": return "自动 (auto)"
        case "accept-edits": return "自动编辑"
        case "default": return "默认"
        default: return item.label ?? item.id
        }
    }

    private var sheetBackground: Color {
        Color(uiColor: .systemGroupedBackground)
    }

    private var cardBackground: Color {
        Color(uiColor: .secondarySystemGroupedBackground)
    }

    var body: some View {
        VStack(spacing: 16) {
            Text("配置")
                .font(.headline.weight(.semibold))
                .padding(.top, 18)

            if let failure {
                Text(failure)
                    .font(.footnote)
                    .foregroundStyle(.red)
                    .multilineTextAlignment(.center)
                    .padding(.horizontal, 20)
            }

            if let choices {
                ScrollView {
                    VStack(spacing: 14) {
                        configCard(choices)
                        resetCard(choices)
                    }
                    .padding(.horizontal, 18)
                    .padding(.bottom, 4)
                }
                .scrollBounceBehavior(.basedOnSize)
            } else if failure == nil {
                VStack(spacing: 10) {
                    ProgressView()
                    Text("正在识别当前环境与模型…")
                        .font(.footnote)
                        .foregroundStyle(.secondary)
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity)
            } else {
                Spacer(minLength: 12)
            }

            doneButton
                .padding(.horizontal, 18)
                .padding(.bottom, 16)
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .background(sheetBackground.ignoresSafeArea())
        .disabled(busy)
        .task {
            await loadChoices()
        }
    }

    private func configCard(_ choices: Choices) -> some View {
        VStack(spacing: 0) {
            providerRow
            Divider().opacity(0.45).padding(.leading, 16)
            modelRow(choices)
            if let model = selectedModel, !model.variants.isEmpty {
                Divider().opacity(0.45).padding(.leading, 16)
                effortRow(model)
            }
            if !choices.agents.isEmpty {
                Divider().opacity(0.45).padding(.leading, 16)
                agentRow(choices)
            }
        }
        .background(cardBackground, in: RoundedRectangle(cornerRadius: 20, style: .continuous))
        .overlay(
            RoundedRectangle(cornerRadius: 20, style: .continuous)
                .strokeBorder(Color.primary.opacity(0.06), lineWidth: 0.75)
        )
    }

    private var providerRow: some View {
        HStack(spacing: 12) {
            Text("运营商")
                .font(.body)
                .foregroundStyle(.primary)
            Spacer(minLength: 8)
            if isProviderEditable {
                Menu {
                    ForEach(availableProviders, id: \.self) { provider in
                        Button {
                            selectedProvider = provider
                            if let first = filteredModels.first {
                                selectedModelID = first.id
                                if !first.variants.contains(where: { $0.id == variant }) {
                                    variant = ""
                                }
                            }
                        } label: {
                            if provider == selectedProvider {
                                Label(provider, systemImage: "checkmark")
                            } else {
                                Text(provider)
                            }
                        }
                    }
                } label: {
                    menuValueLabel(selectedProvider.isEmpty ? "请选择" : selectedProvider)
                }
                .accessibilityIdentifier("providerChoice")
            } else {
                HStack(spacing: 5) {
                    Image(systemName: "lock.fill")
                        .font(.caption2)
                        .foregroundStyle(.tertiary)
                    Text(fixedProviderName)
                        .font(.body)
                        .foregroundStyle(.secondary)
                        .lineLimit(1)
                }
            }
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 15)
    }

    private func modelRow(_ choices: Choices) -> some View {
        HStack(spacing: 12) {
            Text("模型")
                .font(.body)
                .foregroundStyle(.primary)
            Spacer(minLength: 8)
            if filteredModels.isEmpty {
                Text(choices.runtime?.id == "terminal" ? "未运行 AI CLI" : "暂无可选模型")
                    .font(.subheadline)
                    .foregroundStyle(.secondary)
            } else {
                Menu {
                    ForEach(filteredModels, id: \.id) { item in
                        Button {
                            selectedModelID = item.id
                            if !item.variants.contains(where: { $0.id == variant }) {
                                variant = ""
                            }
                        } label: {
                            let label = isProviderEditable || item.providerID.isEmpty
                                ? item.name
                                : "\(item.providerID) · \(item.name)"
                            if item.id == selectedModelID {
                                Label(label, systemImage: "checkmark")
                            } else {
                                Text(label)
                            }
                        }
                    }
                } label: {
                    menuValueLabel(selectedModel?.name ?? "请选择")
                }
                .accessibilityIdentifier("modelChoice")
            }
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 15)
    }

    private func effortRow(_ model: Choices.Model) -> some View {
        HStack(spacing: 12) {
            Text("强度")
                .font(.body)
                .foregroundStyle(.primary)
            Spacer(minLength: 8)
            Menu {
                Button { variant = "" } label: {
                    if variant.isEmpty {
                        Label("默认", systemImage: "checkmark")
                    } else {
                        Text("默认")
                    }
                }
                ForEach(model.variants, id: \.id) { item in
                    Button { variant = item.id } label: {
                        if item.id == variant {
                            Label(variantDisplayName(item.id), systemImage: "checkmark")
                        } else {
                            Text(variantDisplayName(item.id))
                        }
                    }
                }
            } label: {
                menuValueLabel(variantDisplayName(variant))
            }
            .accessibilityIdentifier("variantChoice")
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 15)
    }

    private func agentRow(_ choices: Choices) -> some View {
        let title = choices.runtime?.modeLabel ?? "模式"
        let currentItem = choices.agents.first(where: { $0.id == agent })
        return HStack(spacing: 12) {
            Text(title)
                .font(.body)
                .foregroundStyle(.primary)
            Spacer(minLength: 8)
            Menu {
                ForEach(choices.agents, id: \.id) { item in
                    Button { agent = item.id } label: {
                        if item.id == agent {
                            Label(compactAgentLabel(item), systemImage: "checkmark")
                        } else {
                            Text(compactAgentLabel(item))
                        }
                    }
                }
            } label: {
                menuValueLabel(currentItem.map(compactAgentLabel) ?? "请选择")
            }
            .accessibilityIdentifier("agentChoice")
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 15)
    }

    private func resetCard(_ choices: Choices) -> some View {
        Button {
            UIImpactFeedbackGenerator(style: .light).impactOccurred()
            selectedProvider = initialProvider
            selectedModelID = initialModelID
            variant = initialVariant
            agent = initialAgent.isEmpty ? (choices.agents.first?.id ?? "") : initialAgent
        } label: {
            Text("重置为默认设置")
                .font(.body)
                .foregroundStyle(Color.blue)
                .frame(maxWidth: .infinity, alignment: .leading)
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

    private var doneButton: some View {
        Button {
            saveAndDismiss()
        } label: {
            Group {
                if busy {
                    ProgressView()
                        .tint(.white)
                } else {
                    Text("完成")
                        .font(.body.weight(.semibold))
                        .foregroundStyle(.white)
                }
            }
            .frame(maxWidth: .infinity)
            .frame(height: 52)
            .background(Color.blue, in: Capsule())
        }
        .buttonStyle(.plain)
        .disabled(busy)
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

    private func saveAndDismiss() {
        guard hasPendingChanges, client.ready else {
            dismiss()
            return
        }
        let modelChanged = selectedModelID != initialModelID || variant != initialVariant
        let agentChanged = agent != initialAgent && !agent.isEmpty
        busy = true
        failure = nil
        Task {
            var ok = true
            if modelChanged, let model = selectedModel {
                let fields: [String: JSONValue] = ["id": .string(model.id), "providerID": .string(model.providerID)]
                    .merging(variant.isEmpty ? [:] : ["variant": .string(variant)]) { _, new in new }
                ok = await session.command(.sessionSwitchModel, kind: .sessionSwitchModel, payload: .object(["model": .object(fields)]))
            }
            if ok && agentChanged {
                ok = await session.command(.sessionSwitchAgent, kind: .sessionSwitchAgent, payload: .object(["agent": .string(agent)]))
            }
            busy = false
            if ok {
                onUpdated?()
                dismiss()
            } else {
                failure = session.error ?? "保存配置失败，请稍后重试。"
            }
        }
    }

    private func loadChoices() async {
        do {
            let value = try await client.request(.selectionList, sessionID: session.summary.id)
            try Task.checkCancellation()
            let decoded = try JSONDecoder().decode(Choices.self, from: JSONEncoder().encode(value))
            guard decoded.agents.count <= 256, decoded.models.count <= 4096,
                  decoded.models.allSatisfy({ $0.variants.count <= 256 }) else { throw RemoteRPCError.malformed }
            choices = decoded
            let resolvedServerAgent: String
            if let currentAgent = decoded.current?.agent,
               decoded.agents.contains(where: { $0.id == currentAgent }) {
                agent = currentAgent
                resolvedServerAgent = currentAgent
            } else if let defaultAgent = decoded.agents.first(where: { $0.id == "default" })?.id {
                agent = defaultAgent
                resolvedServerAgent = ""
            } else if let firstAgent = decoded.agents.first?.id {
                agent = firstAgent
                resolvedServerAgent = ""
            } else {
                resolvedServerAgent = ""
            }
            var matchedModel: Choices.Model?
            if let currentModelID = decoded.current?.modelID {
                matchedModel = decoded.models.first(where: { $0.id.caseInsensitiveCompare(currentModelID) == .orderedSame })
            }
            if matchedModel == nil, let currentModelName = decoded.current?.modelName {
                matchedModel = decoded.models.first(where: { $0.name.caseInsensitiveCompare(currentModelName) == .orderedSame })
            }
            if matchedModel == nil {
                matchedModel = decoded.models.first
            }
            if let matchedModel {
                selectedProvider = matchedModel.providerID
                selectedModelID = matchedModel.id
                if let currentVariant = decoded.current?.variant,
                   matchedModel.variants.contains(where: { $0.id.caseInsensitiveCompare(currentVariant) == .orderedSame }) {
                    variant = currentVariant.lowercased()
                }
            }
            initialProvider = selectedProvider
            initialModelID = selectedModelID
            initialVariant = variant
            initialAgent = resolvedServerAgent
        } catch is CancellationError {} catch { failure = userMessage(error) }
    }
}

/// The admitted-but-not-yet-promoted prompts of this Session. The interaction
/// comes from dsh-go: a visible queue instead of a toast that vanishes, so the
/// operator can see what will still fire. Promotion — the transcript carrying
/// the prompt as a user message — removes the row.
private struct QueuedPromptsView: View {
    let prompts: [QueuedPrompt]
    @State private var expanded = false

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            Button {
                withAnimation(.snappy(duration: 0.18)) { expanded.toggle() }
            } label: {
                HStack(spacing: 6) {
                    Image(systemName: expanded ? "chevron.down" : "chevron.right")
                        .font(.caption2)
                    Text("已排队 \(prompts.count) 条，本轮结束后依次发送")
                        .font(.caption)
                    Spacer()
                }
            }
            .foregroundStyle(.secondary)
            .accessibilityIdentifier("queuedPromptsToggle")
            if expanded {
                ForEach(prompts) { prompt in
                    VStack(alignment: .leading, spacing: 2) {
                        Text(prompt.text)
                            .font(.caption)
                            .lineLimit(3)
                        Text(prompt.at, style: .time)
                            .font(.caption2)
                            .foregroundStyle(.secondary)
                    }
                    .padding(8)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .background(Color.accentColor.opacity(0.10), in: RoundedRectangle(cornerRadius: 10))
                }
            }
        }
        .padding(8)
        .background(.background, in: RoundedRectangle(cornerRadius: 12))
    }
}

/// Dedicated full-screen Settings interface consolidating account/remote control,
/// display & appearance, chat behavior, storage maintenance, and the user guide.
@MainActor
struct MiaoSettingsView: View {
    var showsArchived = true
    var agent: LocalAgent? = nil
    var remote: AppModel? = nil
    var onOpenProviders: (() -> Void)? = nil
    var onOpenGuide: (() -> Void)? = nil
    var onSyncRemote: (() -> Void)? = nil
    var onOpenLocalSession: ((UUID) -> Void)? = nil
    var onOpenRemoteSession: ((UUID, String) -> Void)? = nil

    @Environment(\.dismiss) private var dismiss
    @Environment(\.openURL) private var openURL
    @AppStorage("miao.language") private var language = ""
    @AppStorage("miao.appearance") private var appearance = ""
    @AppStorage("localAccent") private var accent = 0
    @AppStorage("miao.fontScale") private var fontScale = 0
    @AppStorage("miao.keepAwake") private var keepAwake = false
    @AppStorage("miao.hapticsEnabled") private var hapticsEnabled = true
    @AppStorage("miao.localSessionSortOrder") private var sessionSortOrderRaw = LocalSessionSortOrder.lastInput.rawValue
    @AppStorage("miao.remoteEnabled") private var remoteEnabled = false
    @AppStorage("miao.sidebar.collapsedGroups") private var collapsedGroupsRaw = ""
    @AppStorage("miao.sidebar.collapsedHosts") private var collapsedHostsRaw = ""

    @State private var confirmSignOut = false
    @State private var guideSheetPresented = false
    @State private var cacheNotice: String?
    @State private var expandNotice = false

    private var appVersionText: String {
        let short = Bundle.main.infoDictionary?["CFBundleShortVersionString"] as? String ?? "1.0"
        let build = Bundle.main.infoDictionary?["CFBundleVersion"] as? String ?? ""
        return build.isEmpty ? "v\(short)" : "v\(short) (\(build))"
    }

    var body: some View {
        NavigationStack {
            List {
                if let remote {
                    remoteSection(remote)
                }
                appearanceSection
                interactionSection
                storageSection
                helpAndAboutSection
            }
            .listStyle(.insetGrouped)
            .navigationTitle("设置")
            .navigationBarTitleDisplayMode(.large)
            .toolbar {
                ToolbarItem(placement: .confirmationAction) {
                    Button("完成") { dismiss() }
                        .fontWeight(.semibold)
                }
            }
            .sheet(isPresented: $guideSheetPresented) {
                UserGuideView()
            }
            .alert("退出 GitHub 账号？", isPresented: $confirmSignOut) {
                Button("退出登录", role: .destructive) {
                    remoteEnabled = false
                    if let remote {
                        Task { await remote.signOut() }
                    }
                }
                Button("取消", role: .cancel) {}
            } message: {
                Text("退出后将断开所有远程电脑连接，之后可以随时重新登录。")
            }
        }
    }

    private func remoteSection(_ remote: AppModel) -> some View {
        let onlineCount = remote.clients.values.filter { $0.ready }.count
        let toggleBinding = Binding<Bool>(
            get: { remoteEnabled && remote.accountSignedIn },
            set: { enabled in
                if enabled {
                    remoteEnabled = true
                    if !remote.accountSignedIn {
                        Task {
                            await remote.signInWithOAuth(provider: "github")
                            if !remote.accountSignedIn { remoteEnabled = false }
                        }
                    } else {
                        onSyncRemote?()
                    }
                } else {
                    remoteEnabled = false
                }
            }
        )
        return Section {
            Toggle(isOn: toggleBinding) {
                settingsRowLabel("远程控制", icon: "desktopcomputer", color: .blue)
            }
            .disabled(remote.accountBusy)

            LabeledContent {
                if remote.accountBusy {
                    ProgressView().controlSize(.small)
                } else if remote.accountSignedIn {
                    Text(remote.accountProfile?.displayName ?? "已通过 GitHub 登录")
                        .foregroundStyle(.secondary)
                        .lineLimit(1)
                        .truncationMode(.middle)
                } else {
                    Text("未登录")
                        .foregroundStyle(.secondary)
                }
            } label: {
                settingsRowLabel("当前账号", icon: "person.crop.circle", color: .indigo)
            }

            if remote.accountSignedIn,
               let email = remote.accountProfile?.email,
               email != remote.accountProfile?.displayName {
                LabeledContent {
                    Text(email)
                        .font(.caption)
                        .foregroundStyle(.secondary)
                        .lineLimit(1)
                        .truncationMode(.middle)
                } label: {
                    settingsRowLabel("账号邮箱", icon: "envelope", color: .blue)
                }
            }

            if remote.accountSignedIn {
                if let wallet = remote.walletSnapshot {
                    LabeledContent {
                        HStack(spacing: 6) {
                            MiaoPricingBadge(compact: true)
                            Text("\(wallet.headlineLabel) \(wallet.formattedHeadlineAmount)")
                                .font(.subheadline.monospacedDigit())
                                .foregroundStyle(.primary)
                        }
                    } label: {
                        settingsRowLabel("miao.biz 钱包", icon: "creditcard.fill", color: .orange)
                    }

                    if !wallet.models.isEmpty {
                        DisclosureGroup {
                            ForEach(wallet.models, id: \.self) { modelID in
                                HStack(spacing: 8) {
                                    Image(systemName: "cpu")
                                        .font(.caption)
                                        .foregroundStyle(.secondary)
                                    Text(modelID)
                                        .font(.caption.monospaced())
                                        .foregroundStyle(.primary)
                                        .textSelection(.enabled)
                                    Spacer(minLength: 4)
                                }
                            }
                        } label: {
                            settingsRowLabel("可用模型清单（\(wallet.models.count)）", icon: "list.bullet.rectangle", color: .green)
                        }
                    }

                    if URL(string: wallet.topupURL) != nil {
                        Button {
                            Task {
                                if let url = await remote.authorizedTopupURL(customURL: wallet.topupURL) {
                                    openURL(url)
                                }
                            }
                        } label: {
                            settingsRowLabel("网页充值（\(wallet.models.count) 个模型免配）", icon: "arrow.up.right.square", color: .orange)
                        }
                    }
                }

                LabeledContent {
                    Text("\(onlineCount) / \(remote.hosts.count) 台在线")
                        .foregroundStyle(onlineCount > 0 ? Color.green : Color.secondary)
                } label: {
                    settingsRowLabel("已连接电脑", icon: "network", color: .green)
                }

                LabeledContent {
                    Text(remote.accountURL.isEmpty ? "https://hub.mtty.dev" : remote.accountURL)
                        .font(.caption.monospaced())
                        .foregroundStyle(.secondary)
                        .lineLimit(1)
                        .truncationMode(.middle)
                } label: {
                    settingsRowLabel("中继地址", icon: "server.rack", color: .gray)
                }

                if let onSyncRemote {
                    Button {
                        onSyncRemote()
                    } label: {
                        HStack {
                            settingsRowLabel("刷新电脑列表并重连", icon: "arrow.clockwise", color: .teal)
                            if remote.directoryRefreshing {
                                Spacer()
                                ProgressView().controlSize(.small)
                            }
                        }
                    }
                    .disabled(remote.directoryRefreshing)
                }

                Button(role: .destructive) {
                    confirmSignOut = true
                } label: {
                    Label("退出 GitHub 账号", systemImage: "rectangle.portrait.and.arrow.right")
                }
            } else {
                Button {
                    remoteEnabled = true
                    Task {
                        await remote.signInWithOAuth(provider: "github")
                        if !remote.accountSignedIn { remoteEnabled = false }
                    }
                } label: {
                    settingsRowLabel("使用 GitHub 登录", icon: "person.badge.key", color: .blue)
                }
                .disabled(remote.accountBusy)
            }
        } header: {
            Text("远程控制与账号")
        } footer: {
            Text("与电脑端 mtty 登录同一 GitHub 账号即可自动发现电脑，消息全程端到端加密。")
        }
    }

    private var appearanceSection: some View {
        Section {
            VStack(alignment: .leading, spacing: 8) {
                settingsRowLabel("界面语言", icon: "globe", color: .blue)
                Picker("语言", selection: $language) {
                    Text("跟随系统").tag("")
                    Text("简体中文").tag("zh-Hans")
                    Text("English").tag("en")
                }
                .pickerStyle(.segmented)
            }
            .padding(.vertical, 2)

            VStack(alignment: .leading, spacing: 8) {
                settingsRowLabel("外观模式", icon: "circle.lefthalf.filled", color: .purple)
                Picker("外观", selection: $appearance) {
                    Text("跟随系统").tag("")
                    Text("浅色").tag("light")
                    Text("深色").tag("dark")
                }
                .pickerStyle(.segmented)
            }
            .padding(.vertical, 2)

            VStack(alignment: .leading, spacing: 8) {
                settingsRowLabel("主题色", icon: "paintbrush.fill", color: .pink)
                Picker("主题色", selection: $accent) {
                    Text("默认").tag(0)
                    Text("绿").tag(1)
                    Text("橙").tag(2)
                    Text("紫").tag(3)
                }
                .pickerStyle(.segmented)
            }
            .padding(.vertical, 2)

            VStack(alignment: .leading, spacing: 8) {
                settingsRowLabel("字体大小", icon: "textformat.size", color: .orange)
                Picker("字体大小", selection: $fontScale) {
                    Text("小").tag(-1)
                    Text("标准").tag(0)
                    Text("大").tag(1)
                    Text("特大").tag(2)
                }
                .pickerStyle(.segmented)
            }
            .padding(.vertical, 2)
        } header: {
            Text("显示与外观")
        } footer: {
            Text("仅影响这台手机上的界面显示，不改动电脑端配置与模型输出。")
        }
    }

    private var totalArchivedCount: Int {
        let localCount = agent?.archivedSessions.count ?? 0
        var remoteCount = 0
        if let remote {
            for host in remote.hosts {
                guard let client = remote.clients[host.id] else { continue }
                var seen = Set<String>()
                for list in client.lists.values {
                    for item in list where item.archived && seen.insert(item.id).inserted {
                        remoteCount += 1
                    }
                }
            }
        }
        return localCount + remoteCount
    }

    private var interactionSection: some View {
        let taskNotifyBinding = Binding<Bool>(
            get: { AppNotifications.shared.taskNotificationsEnabled },
            set: { enabled in
                Task {
                    await AppNotifications.shared.setTaskNotificationsEnabled(enabled)
                }
            }
        )
        return Section {
            Toggle(isOn: taskNotifyBinding) {
                VStack(alignment: .leading, spacing: 2) {
                    settingsRowLabel("任务完成通知", icon: "bell.badge.fill", color: .red)
                    Text("AI 回复完成或远程电脑需要审批时推送提醒")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                        .padding(.leading, 38)
                }
            }
            .accessibilityIdentifier("taskNotificationsToggle")

            if AppNotifications.shared.isTaskNotificationPermissionDenied {
                Button {
                    if let url = URL(string: UIApplication.openSettingsURLString) {
                        openURL(url)
                    }
                } label: {
                    settingsRowLabel("前往系统设置开启通知权限", icon: "gearshape.fill", color: .orange)
                }
            }

            let liveActivityBinding = Binding<Bool>(
                get: { ContinuedTurnCoordinator.shared.liveActivityEnabled },
                set: { ContinuedTurnCoordinator.shared.liveActivityEnabled = $0 }
            )
            Toggle(isOn: liveActivityBinding) {
                VStack(alignment: .leading, spacing: 2) {
                    settingsRowLabel("灵动岛后台提示", icon: "platter.filled.top.iphone", color: .blue)
                    Text("切出软件时持续后台生成，并在灵动岛实时显示生成字数")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                        .padding(.leading, 38)
                }
            }
            .accessibilityIdentifier("liveActivityToggle")

            Toggle(isOn: $keepAwake) {
                settingsRowLabel("对话时防止自动锁屏", icon: "sun.max.fill", color: .yellow)
            }

            Toggle(isOn: $hapticsEnabled) {
                settingsRowLabel("操作触感反馈", icon: "hand.tap.fill", color: .cyan)
            }

            Picker(selection: $sessionSortOrderRaw) {
                ForEach(LocalSessionSortOrder.allCases) { option in
                    Text(option.label).tag(option.rawValue)
                }
            } label: {
                settingsRowLabel("会话排序方式", icon: "arrow.up.arrow.down", color: .indigo)
            }
            .accessibilityIdentifier("sessionSortOrder")

            if showsArchived {
                NavigationLink {
                    ArchivedSessionsView(
                        agent: agent,
                        remote: remote,
                        onSyncRemote: onSyncRemote,
                        onOpenLocalSession: { id in
                            if let onOpenLocalSession {
                                onOpenLocalSession(id)
                            } else {
                                agent?.selectSession(id)
                                dismiss()
                            }
                        },
                        onOpenRemoteSession: { hostID, sessionID in
                            if let onOpenRemoteSession {
                                onOpenRemoteSession(hostID, sessionID)
                            } else {
                                dismiss()
                            }
                        }
                    )
                } label: {
                    HStack {
                        settingsRowLabel("已归档会话", icon: "archivebox.fill", color: .brown)
                        Spacer()
                        Text(totalArchivedCount > 0 ? "\(totalArchivedCount)" : "暂无")
                            .font(.subheadline)
                            .foregroundStyle(.secondary)
                    }
                }
                .accessibilityIdentifier("archivedSessionsLink")
            }

            if let agent {
                Toggle(isOn: Binding(
                    get: { agent.autoAllowTools },
                    set: { agent.autoAllowTools = $0 }
                )) {
                    settingsRowLabel("自动允许本机工具", icon: "wrench.and.screwdriver.fill", color: .mint)
                }
                .accessibilityIdentifier("localAutoAllow")
            }

            if let onOpenProviders {
                Button {
                    onOpenProviders()
                } label: {
                    HStack {
                        settingsRowLabel("本机模型与服务商", icon: "key.horizontal.fill", color: .blue)
                        Spacer()
                        Image(systemName: "chevron.right")
                            .font(.caption.weight(.semibold))
                            .foregroundStyle(.tertiary)
                    }
                }
                .foregroundStyle(.primary)
            }
        } header: {
            Text("对话与交互")
        } footer: {
            Text("开启「防止自动锁屏」后，盯着电脑执行长任务时手机屏幕不会自动熄灭。")
        }
    }

    private var storageSection: some View {
        Section {
            Button {
                collapsedGroupsRaw = ""
                collapsedHostsRaw = ""
                expandNotice = true
            } label: {
                HStack {
                    settingsRowLabel("展开全部侧栏分组", icon: "rectangle.expand.vertical", color: .indigo)
                    Spacer()
                    if expandNotice {
                        Text("已重置")
                            .font(.caption)
                            .foregroundStyle(.green)
                    }
                }
            }
            .foregroundStyle(.primary)

            Button {
                cacheNotice = clearTemporaryUploadCache()
            } label: {
                HStack {
                    settingsRowLabel("清理临时上传缓存", icon: "trash.fill", color: .red)
                    Spacer()
                    if let cacheNotice {
                        Text(cacheNotice)
                            .font(.caption)
                            .foregroundStyle(.secondary)
                    }
                }
            }
            .foregroundStyle(.primary)
        } header: {
            Text("整理与缓存")
        }
    }

    private var helpAndAboutSection: some View {
        Section {
            Button {
                if let onOpenGuide {
                    onOpenGuide()
                } else {
                    guideSheetPresented = true
                }
            } label: {
                HStack {
                    settingsRowLabel("新手使用手册", icon: "book.closed.fill", color: .blue)
                    Spacer()
                    Image(systemName: "chevron.right")
                        .font(.caption.weight(.semibold))
                        .foregroundStyle(.tertiary)
                }
            }
            .foregroundStyle(.primary)

            if let url = URL(string: "https://mtty.dev/zh/docs/getting-started/") {
                Link(destination: url) {
                    HStack {
                        settingsRowLabel("在线官网文档", icon: "safari.fill", color: .teal)
                        Spacer()
                        Text("mtty.dev")
                            .font(.caption)
                            .foregroundStyle(.secondary)
                    }
                }
                .foregroundStyle(.primary)
            }

            LabeledContent {
                Text(appVersionText)
                    .font(.footnote.monospaced())
                    .foregroundStyle(.secondary)
            } label: {
                settingsRowLabel("应用版本", icon: "info.circle.fill", color: .gray)
            }
        } header: {
            Text("帮助与关于")
        }
    }

    private func settingsRowLabel(_ title: String, icon: String, color: Color) -> some View {
        HStack(spacing: 12) {
            Image(systemName: icon)
                .font(.system(size: 13, weight: .semibold))
                .foregroundStyle(.white)
                .frame(width: 26, height: 26)
                .background(color, in: RoundedRectangle(cornerRadius: 6, style: .continuous))
            Text(title)
        }
    }

    private func clearTemporaryUploadCache() -> String {
        let fm = FileManager.default
        let tmp = fm.temporaryDirectory
        let urls = (try? fm.contentsOfDirectory(at: tmp, includingPropertiesForKeys: [.fileSizeKey], options: [])) ?? []
        var removedCount = 0
        var freedBytes: Int64 = 0
        for url in urls {
            let name = url.lastPathComponent
            if name.hasPrefix("miao-") || name.hasPrefix("upload-") || name.hasSuffix(".tmp") || name.hasSuffix(".mov") || name.hasSuffix(".mp4") {
                if let size = (try? url.resourceValues(forKeys: [.fileSizeKey]))?.fileSize {
                    freedBytes += Int64(size)
                }
                if (try? fm.removeItem(at: url)) != nil {
                    removedCount += 1
                }
            }
        }
        if removedCount == 0 {
            return "已是干净状态"
        }
        let mb = Double(freedBytes) / (1024 * 1024)
        if mb >= 0.1 {
            return String(format: "已清理 %.1f MB", mb)
        }
        return "已清理 \(removedCount) 项"
    }
}

/// Dedicated archive manager inside Settings for browsing, reopening, unarchiving,
/// and deleting archived local and remote sessions.
@MainActor
private struct ArchivedSessionsView: View {
    var agent: LocalAgent?
    var remote: AppModel?
    var onSyncRemote: (() -> Void)?
    var onOpenLocalSession: (UUID) -> Void
    var onOpenRemoteSession: (UUID, String) -> Void

    @State private var query = ""
    @State private var busyIDs: Set<String> = []
    @State private var actionError: String?
    @State private var pendingRemoteDelete: (hostID: UUID, summary: SessionSummary)?

    private var trimmedQuery: String {
        query.trimmingCharacters(in: .whitespacesAndNewlines)
    }

    private var filteredLocalSessions: [LocalSession] {
        guard let agent else { return [] }
        let archived = agent.archivedSessions
        guard !trimmedQuery.isEmpty else { return archived }
        let groupNames = Dictionary(uniqueKeysWithValues: agent.groups.map { ($0.id, $0.name) })
        return archived.filter { session in
            session.title.localizedCaseInsensitiveContains(trimmedQuery)
                || session.messages.contains { $0.text.localizedCaseInsensitiveContains(trimmedQuery) }
                || (session.groupID.flatMap { groupNames[$0] }?.localizedCaseInsensitiveContains(trimmedQuery) ?? false)
        }
    }

    private struct ArchivedHostSection: Identifiable {
        let hostID: UUID
        let hostName: String
        let client: HostClient
        let sessions: [SessionSummary]
        var id: UUID { hostID }
    }

    private struct ArchivedRowItem: Identifiable {
        let hostID: UUID
        let summary: SessionSummary
        var id: String { "\(hostID.uuidString):\(summary.id)" }
    }

    private var filteredRemoteSections: [ArchivedHostSection] {
        guard let remote else { return [] }
        var sections: [ArchivedHostSection] = []
        for record in remote.hosts {
            guard let client = remote.clients[record.id] else { continue }
            var seen = Set<String>()
            var archived: [SessionSummary] = []
            for list in client.lists.values {
                for item in list where item.archived && seen.insert(item.id).inserted {
                    archived.append(item)
                }
            }
            archived.sort { lhs, rhs in
                let lDate = lhs.updated ?? lhs.created ?? .distantPast
                let rDate = rhs.updated ?? rhs.created ?? .distantPast
                return lDate > rDate
            }
            if !trimmedQuery.isEmpty {
                archived = archived.filter {
                    $0.title.localizedCaseInsensitiveContains(trimmedQuery)
                        || record.host.label.localizedCaseInsensitiveContains(trimmedQuery)
                }
            }
            if !archived.isEmpty {
                sections.append(ArchivedHostSection(
                    hostID: record.id,
                    hostName: record.host.label,
                    client: client,
                    sessions: archived
                ))
            }
        }
        return sections
    }

    private var isEmpty: Bool {
        filteredLocalSessions.isEmpty && filteredRemoteSections.isEmpty
    }

    var body: some View {
        Group {
            if isEmpty {
                ContentUnavailableView {
                    Label(
                        trimmedQuery.isEmpty ? "暂无已归档会话" : "没有找到匹配的归档会话",
                        systemImage: "archivebox"
                    )
                } description: {
                    Text(
                        trimmedQuery.isEmpty
                            ? "在侧栏长按任意会话，或点聊天页右上角「…」，即可将不常用的会话归档到这里。"
                            : "试试更换关键词搜索。"
                    )
                }
            } else {
                List {
                    if !filteredLocalSessions.isEmpty, let agent {
                        Section {
                            ForEach(filteredLocalSessions) { session in
                                localRow(session, agent: agent)
                            }
                        } header: {
                            Text("本机会话 · \(filteredLocalSessions.count)")
                        }
                    }

                    ForEach(filteredRemoteSections) { section in
                        Section {
                            ForEach(section.sessions.map { ArchivedRowItem(hostID: section.hostID, summary: $0) }) { item in
                                remoteRow(item.summary, hostID: item.hostID, client: section.client)
                            }
                        } header: {
                            HStack(spacing: 6) {
                                Image(systemName: "desktopcomputer")
                                Text("\(section.hostName) · \(section.sessions.count)")
                            }
                        }
                    }
                }
                .listStyle(.insetGrouped)
            }
        }
        .navigationTitle("已归档会话")
        .navigationBarTitleDisplayMode(.inline)
        .searchable(text: $query, prompt: "搜索已归档会话")
        .toolbar {
            if let remote, remote.accountSignedIn {
                ToolbarItem(placement: .topBarTrailing) {
                    Button {
                        onSyncRemote?()
                        Task {
                            for client in remote.clients.values where client.ready {
                                await client.refreshLists()
                            }
                        }
                    } label: {
                        if remote.directoryRefreshing {
                            ProgressView().controlSize(.small)
                        } else {
                            Image(systemName: "arrow.clockwise")
                        }
                    }
                    .disabled(remote.directoryRefreshing)
                    .accessibilityLabel("刷新已归档会话")
                }
            }
        }
        .alert("操作失败", isPresented: Binding(get: { actionError != nil }, set: { if !$0 { actionError = nil } })) {
            Button("知道了", role: .cancel) { actionError = nil }
        } message: {
            if let actionError { Text(actionError) }
        }
        .alert(
            "永久删除远程会话？",
            isPresented: Binding(get: { pendingRemoteDelete != nil }, set: { if !$0 { pendingRemoteDelete = nil } })
        ) {
            if let target = pendingRemoteDelete {
                Button("永久删除", role: .destructive) {
                    pendingRemoteDelete = nil
                    Task { await deleteRemoteSession(hostID: target.hostID, summary: target.summary) }
                }
            }
            Button("取消", role: .cancel) { pendingRemoteDelete = nil }
        } message: {
            if let target = pendingRemoteDelete {
                let name = target.summary.title.isEmpty ? "新会话" : target.summary.title
                Text("将从电脑永久删除会话「\(name)」，此操作无法撤销。")
            }
        }
    }

    private func localRow(_ session: LocalSession, agent: LocalAgent) -> some View {
        let groupName = session.groupID.flatMap { id in agent.groups.first(where: { $0.id == id })?.name }
        let visibleMessageCount = session.messages.filter { $0.role != .tool }.count
        return Button {
            onOpenLocalSession(session.id)
        } label: {
            HStack(spacing: 10) {
                VStack(alignment: .leading, spacing: 3) {
                    Text(session.title.isEmpty ? "新会话" : session.title)
                        .font(.body)
                        .foregroundStyle(.primary)
                        .lineLimit(1)
                    HStack(spacing: 6) {
                        if let groupName, !groupName.isEmpty {
                            Text(groupName)
                            Text("·")
                        }
                        Text("\(visibleMessageCount) 条消息")
                        if let archivedAt = session.archivedAt {
                            Text("·")
                            Text(archivedAt, style: .relative)
                        }
                    }
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
                }
                Spacer(minLength: 8)
                Image(systemName: "chevron.right")
                    .font(.caption.weight(.semibold))
                    .foregroundStyle(.tertiary)
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .swipeActions(edge: .trailing, allowsFullSwipe: false) {
            Button(role: .destructive) {
                agent.deleteSession(session.id)
            } label: {
                Label("删除", systemImage: "trash")
            }
            Button {
                agent.unarchiveSession(session.id)
            } label: {
                Label("取消归档", systemImage: "tray.and.arrow.up")
            }
            .tint(.blue)
        }
        .contextMenu {
            Button {
                onOpenLocalSession(session.id)
            } label: {
                Label("查看会话", systemImage: "bubble.left.and.bubble.right")
            }
            Button {
                agent.unarchiveSession(session.id)
            } label: {
                Label("取消归档", systemImage: "tray.and.arrow.up")
            }
            Button(role: .destructive) {
                agent.deleteSession(session.id)
            } label: {
                Label("删除", systemImage: "trash")
            }
        }
    }

    private func remoteRow(_ summary: SessionSummary, hostID: UUID, client: HostClient) -> some View {
        let key = "\(hostID.uuidString):\(summary.id)"
        let isBusy = busyIDs.contains(key)
        let canUnarchive = client.ready && client.record.grant.permissions.contains(.sessionRename)
        let canDelete = client.ready && client.record.grant.permissions.contains(.sessionDelete)
        return Button {
            onOpenRemoteSession(hostID, summary.id)
        } label: {
            HStack(spacing: 10) {
                VStack(alignment: .leading, spacing: 3) {
                    Text(summary.title.isEmpty ? "新会话" : summary.title)
                        .font(.body)
                        .foregroundStyle(.primary)
                        .lineLimit(1)
                    HStack(spacing: 6) {
                        Text(client.ready ? "已连接" : "离线")
                            .foregroundStyle(client.ready ? Color.green : Color.secondary)
                        if let date = summary.updated ?? summary.created {
                            Text("·")
                            Text(date, style: .relative)
                        }
                    }
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
                }
                Spacer(minLength: 8)
                if isBusy {
                    ProgressView().controlSize(.small)
                } else {
                    Image(systemName: "chevron.right")
                        .font(.caption.weight(.semibold))
                        .foregroundStyle(.tertiary)
                }
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .disabled(isBusy)
        .swipeActions(edge: .trailing, allowsFullSwipe: false) {
            if canDelete {
                Button(role: .destructive) {
                    pendingRemoteDelete = (hostID, summary)
                } label: {
                    Label("删除", systemImage: "trash")
                }
            }
            if canUnarchive {
                Button {
                    Task { await unarchiveRemoteSession(hostID: hostID, client: client, summary: summary) }
                } label: {
                    Label("取消归档", systemImage: "tray.and.arrow.up")
                }
                .tint(.blue)
            }
        }
        .contextMenu {
            Button {
                onOpenRemoteSession(hostID, summary.id)
            } label: {
                Label("查看会话", systemImage: "bubble.left.and.bubble.right")
            }
            if canUnarchive {
                Button {
                    Task { await unarchiveRemoteSession(hostID: hostID, client: client, summary: summary) }
                } label: {
                    Label("取消归档", systemImage: "tray.and.arrow.up")
                }
            }
            if canDelete {
                Button(role: .destructive) {
                    pendingRemoteDelete = (hostID, summary)
                } label: {
                    Label("永久删除会话", systemImage: "trash")
                }
            }
        }
    }

    private func unarchiveRemoteSession(hostID: UUID, client: HostClient, summary: SessionSummary) async {
        let key = "\(hostID.uuidString):\(summary.id)"
        busyIDs.insert(key)
        defer { busyIDs.remove(key) }
        let remoteSession = client.session(summary)
        let ok = await remoteSession.command(
            .sessionArchive,
            kind: .sessionArchive,
            payload: .object(["archived": .bool(false)])
        )
        if ok {
            await client.refreshLists()
        } else {
            actionError = remoteSession.error ?? "取消归档失败，请稍后重试。"
        }
    }

    private func deleteRemoteSession(hostID: UUID, summary: SessionSummary) async {
        guard let client = remote?.clients[hostID] else { return }
        let key = "\(hostID.uuidString):\(summary.id)"
        busyIDs.insert(key)
        defer { busyIDs.remove(key) }
        let remoteSession = client.session(summary)
        let ok = await remoteSession.command(.sessionRemove, kind: .sessionRemove, payload: .object([:]))
        if ok {
            await client.refreshLists()
        } else {
            actionError = remoteSession.error ?? "删除会话失败，请稍后重试。"
        }
    }
}

private struct UsageWindowItem: Identifiable, Equatable, Sendable {
    let id: String
    let label: String
    let remainingPercent: Double?
    let usedPercent: Double?
    let valueText: String
    let resetText: String?
    let detail: String?

    var progressFraction: Double {
        if let remainingPercent {
            return max(0, min(1, remainingPercent / 100.0))
        }
        if let usedPercent {
            return max(0, min(1, (100.0 - usedPercent) / 100.0))
        }
        return 0
    }

    var isWarning: Bool {
        guard let remaining = remainingPercent else { return false }
        return remaining <= 20 && remaining > 5
    }

    var isCritical: Bool {
        guard let remaining = remainingPercent else { return false }
        return remaining <= 5
    }
}

private struct UsageMetricItem: Identifiable, Equatable, Sendable {
    let id: String
    let label: String
    let value: String
}

private struct CommandInspectionResult: Equatable, Sendable {
    let command: String
    let title: String
    let subtitle: String?
    let windows: [UsageWindowItem]
    let metrics: [UsageMetricItem]
    let rawText: String?

    init(from value: JSONValue, fallbackCommand: String) {
        command = value["command"]?.string ?? fallbackCommand
        title = value["title"]?.string ?? "智能体使用限额"
        subtitle = value["subtitle"]?.string
        windows = (value["windows"]?.array ?? []).enumerated().compactMap { index, entry in
            guard let label = entry["label"]?.string, !label.isEmpty else { return nil }
            let remaining = entry["remainingPercent"]?.number
            let used = entry["usedPercent"]?.number
            let valueText = entry["valueText"]?.string ?? (remaining.map { "剩余 \(Int($0.rounded()))%" } ?? "")
            return UsageWindowItem(
                id: "\(index)-\(label)",
                label: label,
                remainingPercent: remaining,
                usedPercent: used,
                valueText: valueText,
                resetText: entry["resetText"]?.string,
                detail: entry["detail"]?.string
            )
        }
        metrics = (value["metrics"]?.array ?? []).enumerated().compactMap { index, entry in
            guard let label = entry["label"]?.string,
                  let text = entry["value"]?.string,
                  !label.isEmpty, !text.isEmpty else { return nil }
            return UsageMetricItem(id: "\(index)-\(label)", label: label, value: text)
        }
        if let raw = value["rawText"]?.string?.trimmingCharacters(in: .whitespacesAndNewlines), !raw.isEmpty {
            rawText = raw
        } else {
            rawText = nil
        }
    }
}

private struct CommandInspectionState: Identifiable, Equatable, Sendable {
    let id: UUID
    let command: String
    let title: String
    let loading: Bool
    let result: CommandInspectionResult?
    let errorMessage: String?

    init(
        id: UUID = UUID(),
        command: String,
        title: String,
        loading: Bool,
        result: CommandInspectionResult? = nil,
        errorMessage: String? = nil
    ) {
        self.id = id
        self.command = command
        self.title = title
        self.loading = loading
        self.result = result
        self.errorMessage = errorMessage
    }
}

@MainActor
private struct CommandInspectionSheet: View {
    let state: CommandInspectionState
    let onRefresh: () -> Void
    let onSendAsPrompt: () -> Void
    @Environment(\.dismiss) private var dismiss
    @State private var showInfo = false
    @State private var showRaw = false
    @State private var copied = false

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 16) {
                headerRow
                if showInfo {
                    infoBanner
                }
                if state.loading {
                    loadingCard
                } else if let errorMessage = state.errorMessage {
                    errorCard(errorMessage)
                } else if let result = state.result {
                    resultContent(result)
                }
            }
            .padding(20)
        }
        .background(Color(uiColor: .systemGroupedBackground))
    }

    private var headerRow: some View {
        HStack(spacing: 8) {
            Text(state.title)
                .font(.title3.weight(.bold))
            Button {
                withAnimation(.snappy(duration: 0.2)) { showInfo.toggle() }
            } label: {
                Image(systemName: "info.circle")
                    .font(.body)
                    .foregroundStyle(.secondary)
            }
            .buttonStyle(.plain)
            .accessibilityLabel("查看来源说明")
            Spacer(minLength: 8)
            Button {
                UIImpactFeedbackGenerator(style: .light).impactOccurred()
                onRefresh()
            } label: {
                Image(systemName: "arrow.clockwise")
                    .font(.subheadline.weight(.semibold))
                    .foregroundStyle(.secondary)
                    .frame(width: 30, height: 30)
                    .background(Color.primary.opacity(0.06), in: Circle())
            }
            .buttonStyle(.plain)
            .disabled(state.loading)
            .accessibilityLabel("刷新")
            Button { dismiss() } label: {
                Image(systemName: "xmark")
                    .font(.subheadline.weight(.semibold))
                    .foregroundStyle(.secondary)
                    .frame(width: 30, height: 30)
                    .background(Color.primary.opacity(0.06), in: Circle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel("关闭")
        }
    }

    private var infoBanner: some View {
        HStack(spacing: 8) {
            Image(systemName: "desktopcomputer")
                .font(.caption)
                .foregroundStyle(.secondary)
            Text(infoDescription)
                .font(.caption)
                .foregroundStyle(.secondary)
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 8)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(Color(uiColor: .secondarySystemGroupedBackground), in: RoundedRectangle(cornerRadius: 12, style: .continuous))
    }

    private var infoDescription: String {
        if let subtitle = state.result?.subtitle, !subtitle.isEmpty {
            return "数据来自电脑端 \(subtitle)（指令：\(state.command)）"
        }
        return "数据实时同步自电脑端会话（指令：\(state.command)）"
    }

    private var loadingCard: some View {
        HStack(spacing: 12) {
            ProgressView()
            Text("正在从电脑获取 \(state.command)…")
                .font(.subheadline)
                .foregroundStyle(.secondary)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(20)
        .background(Color(uiColor: .secondarySystemGroupedBackground), in: RoundedRectangle(cornerRadius: 20, style: .continuous))
        .overlay(
            RoundedRectangle(cornerRadius: 20, style: .continuous)
                .strokeBorder(Color.primary.opacity(0.08), lineWidth: 1)
        )
    }

    private func errorCard(_ message: String) -> some View {
        VStack(alignment: .leading, spacing: 12) {
            Text(message)
                .font(.subheadline)
                .foregroundStyle(.secondary)
            HStack(spacing: 10) {
                Button("重试") { onRefresh() }
                    .buttonStyle(.borderedProminent)
                    .controlSize(.small)
                Button("改为直接发送到对话") { onSendAsPrompt() }
                    .buttonStyle(.bordered)
                    .controlSize(.small)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(18)
        .background(Color(uiColor: .secondarySystemGroupedBackground), in: RoundedRectangle(cornerRadius: 20, style: .continuous))
        .overlay(
            RoundedRectangle(cornerRadius: 20, style: .continuous)
                .strokeBorder(Color.primary.opacity(0.08), lineWidth: 1)
        )
    }

    @ViewBuilder
    private func resultContent(_ result: CommandInspectionResult) -> some View {
        if !result.windows.isEmpty {
            quotaCard(result.windows)
        }
        if !result.metrics.isEmpty {
            metricsCard(result.metrics)
        }
        if let rawText = result.rawText {
            if result.windows.isEmpty && result.metrics.isEmpty {
                rawOutputBox(rawText)
            } else {
                DisclosureGroup("查看终端原文", isExpanded: $showRaw) {
                    rawOutputBox(rawText)
                        .padding(.top, 8)
                }
                .font(.footnote.weight(.medium))
                .foregroundStyle(.secondary)
                .padding(.horizontal, 16)
                .padding(.vertical, 12)
                .background(Color(uiColor: .secondarySystemGroupedBackground), in: RoundedRectangle(cornerRadius: 16, style: .continuous))
            }
        }
    }

    private func quotaCard(_ windows: [UsageWindowItem]) -> some View {
        VStack(alignment: .leading, spacing: 0) {
            ForEach(Array(windows.enumerated()), id: \.element.id) { index, item in
                windowRow(item)
                if index < windows.count - 1 {
                    Divider()
                        .opacity(0.5)
                        .padding(.vertical, 14)
                }
            }
        }
        .padding(18)
        .background(Color(uiColor: .secondarySystemGroupedBackground), in: RoundedRectangle(cornerRadius: 20, style: .continuous))
        .overlay(
            RoundedRectangle(cornerRadius: 20, style: .continuous)
                .strokeBorder(Color.primary.opacity(0.08), lineWidth: 1)
        )
    }

    private func windowRow(_ item: UsageWindowItem) -> some View {
        let barColor: Color = item.isCritical ? .red : (item.isWarning ? .orange : .blue)
        return VStack(alignment: .leading, spacing: 10) {
            HStack(alignment: .firstTextBaseline, spacing: 8) {
                Text(item.label)
                    .font(.headline)
                    .foregroundStyle(.primary)
                Spacer(minLength: 8)
                Text(item.valueText)
                    .font(.subheadline.weight(.medium))
                    .foregroundStyle(item.isCritical ? .red : (item.isWarning ? .orange : .secondary))
            }
            GeometryReader { geo in
                ZStack(alignment: .leading) {
                    Capsule()
                        .fill(barColor.opacity(0.18))
                    Capsule()
                        .fill(barColor)
                        .frame(width: max(item.progressFraction > 0 ? 6 : 0, geo.size.width * item.progressFraction))
                }
            }
            .frame(height: 8)
            if item.resetText != nil || item.detail != nil {
                HStack(spacing: 8) {
                    if let resetText = item.resetText {
                        Text(resetText)
                            .font(.footnote)
                            .foregroundStyle(.secondary)
                    }
                    Spacer(minLength: 8)
                    if let detail = item.detail {
                        Text(detail)
                            .font(.caption)
                            .foregroundStyle(.secondary)
                    }
                }
            }
        }
    }

    private func metricsCard(_ metrics: [UsageMetricItem]) -> some View {
        VStack(alignment: .leading, spacing: 10) {
            ForEach(Array(metrics.enumerated()), id: \.element.id) { index, metric in
                HStack(alignment: .firstTextBaseline, spacing: 12) {
                    Text(metric.label)
                        .font(.footnote)
                        .foregroundStyle(.secondary)
                    Spacer(minLength: 8)
                    Text(metric.value)
                        .font(.footnote.weight(.medium))
                        .foregroundStyle(.primary)
                        .multilineTextAlignment(.trailing)
                        .textSelection(.enabled)
                }
                if index < metrics.count - 1 {
                    Divider().opacity(0.45)
                }
            }
        }
        .padding(16)
        .background(Color(uiColor: .secondarySystemGroupedBackground), in: RoundedRectangle(cornerRadius: 18, style: .continuous))
        .overlay(
            RoundedRectangle(cornerRadius: 18, style: .continuous)
                .strokeBorder(Color.primary.opacity(0.08), lineWidth: 1)
        )
    }

    private func rawOutputBox(_ text: String) -> some View {
        VStack(alignment: .leading, spacing: 10) {
            Text(text)
                .font(.system(.caption, design: .monospaced))
                .foregroundStyle(.primary)
                .textSelection(.enabled)
                .frame(maxWidth: .infinity, alignment: .leading)
            HStack {
                Spacer()
                Button {
                    UIPasteboard.general.string = text
                    copied = true
                    Task {
                        try? await Task.sleep(for: .seconds(1.5))
                        copied = false
                    }
                } label: {
                    Label(copied ? "已复制" : "复制", systemImage: copied ? "checkmark" : "doc.on.doc")
                        .font(.caption)
                }
                .buttonStyle(.bordered)
                .controlSize(.mini)
            }
        }
        .padding(14)
        .background(Color(uiColor: .secondarySystemGroupedBackground), in: RoundedRectangle(cornerRadius: 16, style: .continuous))
        .overlay(
            RoundedRectangle(cornerRadius: 16, style: .continuous)
                .strokeBorder(Color.primary.opacity(0.08), lineWidth: 1)
        )
    }
}

private struct RemoteFileReference: Identifiable, Hashable, Sendable {
    let path: String
    let label: String
    let explicit: Bool
    var id: String { path }
}

private let remoteCardDeliverableExtensions: Set<String> = [
    "pdf", "png", "jpg", "jpeg", "webp", "gif", "heic", "svg",
    "mp4", "mov", "webm", "mp3", "m4a", "wav",
    "zip", "tar", "gz", "tgz",
    "doc", "docx", "xls", "xlsx", "ppt", "pptx", "csv",
    "md", "markdown", "txt", "html", "htm", "epub",
]

private func extractRemoteFileReferences(from text: String) -> [RemoteFileReference] {
    guard !text.isEmpty else { return [] }
    var seen = Set<String>()
    var results: [RemoteFileReference] = []

    func isStandaloneMatch(_ matchRange: NSRange, in nsText: NSString) -> Bool {
        let lineRange = nsText.lineRange(for: matchRange)
        let line = nsText.substring(with: lineRange)
        let matched = nsText.substring(with: matchRange)
        let stripped = line
            .replacingOccurrences(of: matched, with: "")
            .trimmingCharacters(in: CharacterSet.whitespacesAndNewlines.union(CharacterSet(charactersIn: "-*•·:：()（）`")))
        return stripped.isEmpty
    }

    func appendIfValid(rawPath: String, label: String?, explicit: Bool, standaloneLine: Bool, allowSourceCode: Bool) {
        guard results.count < 8 else { return }
        var cleaned = rawPath.trimmingCharacters(in: .whitespacesAndNewlines)
            .trimmingCharacters(in: CharacterSet(charactersIn: "`\"'()<>[]，。；、"))
        let hasLineAnchor = cleaned.range(of: #"#L\d+(?:-L?\d+)?$"#, options: .regularExpression) != nil
        if hasLineAnchor && !allowSourceCode {
            // Code line-range citations like file:///foo.swift#L10-L20 stay clickable inline links without card clutter.
            return
        }
        if cleaned.hasPrefix("file://") {
            if let url = URL(string: cleaned) {
                cleaned = url.path
            } else {
                let raw = String(cleaned.dropFirst("file://".count))
                cleaned = raw.removingPercentEncoding ?? raw
            }
            // Normalize Windows drive URI like /C:/Users/... -> C:/Users/...
            if cleaned.count >= 3, cleaned.first == "/" {
                let idx1 = cleaned.index(after: cleaned.startIndex)
                let idx2 = cleaned.index(after: idx1)
                if cleaned[idx1].isLetter && cleaned[idx2] == ":" {
                    cleaned = String(cleaned[idx1...])
                }
            }
        }
        if let hashRange = cleaned.range(of: #"#L\d+(?:-L?\d+)?$"#, options: .regularExpression) {
            cleaned.removeSubrange(hashRange)
        }
        guard !cleaned.isEmpty,
              cleaned.hasPrefix("/") || cleaned.hasPrefix("~/") || cleaned.range(of: #"^[A-Za-z]:[/\\]"#, options: .regularExpression) != nil else {
            return
        }
        let fileName = (cleaned as NSString).lastPathComponent
        guard fileName.contains("."), !fileName.hasSuffix("."), fileName.count >= 3 else { return }
        let ext = (fileName as NSString).pathExtension.lowercased()
        let isDeliverable = remoteCardDeliverableExtensions.contains(ext)
        if !allowSourceCode && !isDeliverable && !standaloneLine {
            // Inline source-code citations in prose (e.g. "改动点（RemoteView.swift、AppModel.swift）") stay clean inline links.
            return
        }
        guard seen.insert(cleaned).inserted else { return }
        let displayLabel = (label?.trimmingCharacters(in: .whitespacesAndNewlines)).flatMap { $0.isEmpty ? nil : $0 } ?? fileName
        results.append(RemoteFileReference(path: cleaned, label: displayLabel, explicit: explicit))
    }

    let nsText = text as NSString
    let fullRange = NSRange(location: 0, length: nsText.length)

    // 1. Markdown file:// links: supports both [a.pdf](file:///path(1)/a.pdf) and [a.pdf](<file:///path (1)/a.pdf>)
    if let openRegex = try? NSRegularExpression(pattern: #"\[([^\]]{1,120})\]\("#) {
        let len = nsText.length
        for match in openRegex.matches(in: text, range: fullRange) {
            let label = nsText.substring(with: match.range(at: 1))
            let destStart = match.range.location + match.range.length
            guard destStart < len else { continue }
            var destEnd = destStart
            var extractedDest: String? = nil
            let firstChar = nsText.character(at: destStart)
            if firstChar == 0x3C { // '<'
                var cursor = destStart + 1
                while cursor < len {
                    let c = nsText.character(at: cursor)
                    if c == 0x0A || c == 0x0D { break }
                    if c == 0x3E { // '>'
                        if cursor + 1 < len && nsText.character(at: cursor + 1) == 0x29 { // ')'
                            extractedDest = nsText.substring(with: NSRange(location: destStart + 1, length: cursor - (destStart + 1)))
                            destEnd = cursor + 2
                        }
                        break
                    }
                    cursor += 1
                }
            } else {
                var depth = 0
                var cursor = destStart
                while cursor < len {
                    let c = nsText.character(at: cursor)
                    if c == 0x0A || c == 0x0D { break }
                    if c == 0x28 { // '('
                        depth += 1
                    } else if c == 0x29 { // ')'
                        if depth == 0 {
                            extractedDest = nsText.substring(with: NSRange(location: destStart, length: cursor - destStart))
                            destEnd = cursor + 1
                            break
                        }
                        depth -= 1
                    }
                    cursor += 1
                }
            }
            if let urlStr = extractedDest?.trimmingCharacters(in: .whitespacesAndNewlines),
               urlStr.lowercased().hasPrefix("file://") {
                let linkRange = NSRange(location: match.range.location, length: max(0, destEnd - match.range.location))
                let standalone = isStandaloneMatch(linkRange, in: nsText)
                appendIfValid(rawPath: urlStr, label: label, explicit: true, standaloneLine: standalone, allowSourceCode: false)
            }
        }
    }

    // 2. Explicit file tags: [文件: /path/to/file] or [file: /path/to/file]
    if let regex = try? NSRegularExpression(pattern: #"\[(?:文件|file|附件已保存到电脑)[:：]\s*([^\]]+)\]"#, options: .caseInsensitive) {
        for match in regex.matches(in: text, range: fullRange) {
            let raw = nsText.substring(with: match.range(at: 1))
            appendIfValid(rawPath: raw, label: nil, explicit: true, standaloneLine: true, allowSourceCode: true)
        }
    }

    // 3. Standalone absolute paths for deliverable file types.
    let extPattern = #"pdf|png|jpe?g|webp|gif|heic|svg|mp4|mov|webm|mp3|m4a|wav|zip|tar|gz|tgz|docx?|xlsx?|pptx?|csv|md|markdown|txt|html?|epub"#
    if let regex = try? NSRegularExpression(
        pattern: #"(?:^|[\s`('":：])((?:/(?:Users|home|tmp|var|opt|mnt|Volumes|etc)/|~/|[A-Za-z]:\\)[^\s`'")\]<>]+?\.(?:\#(extPattern)))(?=$|[\s`'")\]<>,，。；;])"#,
        options: .caseInsensitive
    ) {
        for match in regex.matches(in: text, range: fullRange) {
            let raw = nsText.substring(with: match.range(at: 1))
            let standalone = isStandaloneMatch(match.range(at: 1), in: nsText)
            appendIfValid(rawPath: raw, label: nil, explicit: false, standaloneLine: standalone, allowSourceCode: false)
        }
    }

    return results
}

private func extractStructuredGeneratedFilePaths(from message: JSONValue) -> [String] {
    var paths: [String] = []
    var seen = Set<String>()
    func add(_ raw: String?) {
        guard let trimmed = raw?.trimmingCharacters(in: .whitespacesAndNewlines),
              !trimmed.isEmpty,
              trimmed.hasPrefix("/") || trimmed.hasPrefix("~/") || trimmed.range(of: #"^[A-Za-z]:[/\\]"#, options: .regularExpression) != nil else {
            return
        }
        let key = trimmed.replacingOccurrences(of: "\\", with: "/").lowercased()
        if seen.insert(key).inserted {
            paths.append(trimmed)
        }
    }
    for entry in message["snapshot"]?["files"]?.array ?? [] {
        add(entry.string)
    }
    for part in message["content"]?.array ?? [] {
        guard part["type"]?.string == "tool" else { continue }
        for entry in part["state"]?["outputPaths"]?.array ?? [] {
            add(entry.string)
        }
    }
    return paths
}

private func extractRemoteFileReferences(from text: String, message: JSONValue) -> [RemoteFileReference] {
    var results = extractRemoteFileReferences(from: text)
    var seen = Set(results.map { $0.path.replacingOccurrences(of: "\\", with: "/").lowercased() })
    for rawPath in extractStructuredGeneratedFilePaths(from: message) {
        guard results.count < 8 else { break }
        let key = rawPath.replacingOccurrences(of: "\\", with: "/").lowercased()
        guard seen.insert(key).inserted else { continue }
        let name = (rawPath.replacingOccurrences(of: "\\", with: "/") as NSString).lastPathComponent
        results.append(RemoteFileReference(path: rawPath, label: name.isEmpty ? rawPath : name, explicit: false))
    }
    return results
}

private let sentImageExtensions: Set<String> = [
    "png", "jpg", "jpeg", "webp", "gif", "heic", "heif",
]

private func isSentImageFilePath(_ path: String) -> Bool {
    let ext = (path as NSString).pathExtension.lowercased()
    return sentImageExtensions.contains(ext)
}

private func extractSentAttachmentRefs(from text: String) -> [RemoteFileReference] {
    guard !text.isEmpty,
          let regex = try? NSRegularExpression(
              pattern: #"\[附件已保存到电脑[:：]\s*([^\]]+)\]"#,
              options: .caseInsensitive
          ) else {
        return []
    }
    let nsText = text as NSString
    let matches = regex.matches(in: text, range: NSRange(location: 0, length: nsText.length))
    var seen = Set<String>()
    var results: [RemoteFileReference] = []
    for match in matches {
        let raw = nsText.substring(with: match.range(at: 1)).trimmingCharacters(in: .whitespacesAndNewlines)
        guard !raw.isEmpty, seen.insert(raw).inserted else { continue }
        let name = (raw as NSString).lastPathComponent
        results.append(RemoteFileReference(path: raw, label: name.isEmpty ? raw : name, explicit: true))
    }
    return results
}

private func stripSentAttachmentTags(from text: String) -> String {
    guard !text.isEmpty,
          let regex = try? NSRegularExpression(
              pattern: #"[ \t]*\[附件已保存到电脑[:：]\s*[^\]]+\][ \t]*"#,
              options: .caseInsensitive
          ) else {
        return text
    }
    let range = NSRange(location: 0, length: (text as NSString).length)
    let stripped = regex.stringByReplacingMatches(in: text, range: range, withTemplate: "")
    let collapsed = stripped
        .components(separatedBy: .newlines)
        .filter { !$0.trimmingCharacters(in: .whitespaces).isEmpty }
        .joined(separator: "\n")
    return collapsed.trimmingCharacters(in: .whitespacesAndNewlines)
}

private nonisolated func downsampleImage(atPath path: String, maxPixelSize: CGFloat) -> UIImage? {
    let url = URL(fileURLWithPath: path)
    let sourceOptions: [CFString: Any] = [kCGImageSourceShouldCache: false]
    if let source = CGImageSourceCreateWithURL(url as CFURL, sourceOptions as CFDictionary) {
        let thumbOptions: [CFString: Any] = [
            kCGImageSourceCreateThumbnailFromImageAlways: true,
            kCGImageSourceShouldCacheImmediately: true,
            kCGImageSourceCreateThumbnailWithTransform: true,
            kCGImageSourceThumbnailMaxPixelSize: max(64, Int(maxPixelSize.rounded())),
        ]
        if let cgImage = CGImageSourceCreateThumbnailAtIndex(source, 0, thumbOptions as CFDictionary) {
            return UIImage(cgImage: cgImage)
        }
    }
    return UIImage(contentsOfFile: path)
}

@MainActor
private final class RemoteSentThumbnailCache {
    static let shared = RemoteSentThumbnailCache()
    private var images: [String: UIImage] = [:]
    private var order: [String] = []
    private let capacity = 40
    private var memoryObserver: NSObjectProtocol?

    private init() {
        memoryObserver = NotificationCenter.default.addObserver(
            forName: UIApplication.didReceiveMemoryWarningNotification,
            object: nil,
            queue: .main
        ) { [weak self] _ in
            Task { @MainActor [weak self] in
                self?.removeAll()
            }
        }
    }

    func removeAll() {
        images.removeAll()
        order.removeAll()
    }

    func image(for path: String) -> UIImage? {
        images[path]
    }

    func store(_ image: UIImage, for path: String) {
        if images[path] != nil {
            images[path] = image
            return
        }
        images[path] = image
        order.append(path)
        if order.count > capacity {
            let overflow = order.count - capacity
            for evicted in order.prefix(overflow) {
                images.removeValue(forKey: evicted)
            }
            order.removeFirst(overflow)
        }
    }
}

@MainActor
private struct RemoteSentImageStrip: View {
    let references: [RemoteFileReference]
    let client: HostClient
    let onPreview: (RemoteDownloadedFile) -> Void

    var body: some View {
        let single = references.count == 1
        if single, let ref = references.first {
            RemoteSentImageThumbnail(reference: ref, client: client, single: true, onPreview: onPreview)
        } else {
            LazyVGrid(
                columns: [
                    GridItem(.fixed(112), spacing: 6),
                    GridItem(.fixed(112), spacing: 6),
                ],
                alignment: .trailing,
                spacing: 6
            ) {
                ForEach(references) { ref in
                    RemoteSentImageThumbnail(reference: ref, client: client, single: false, onPreview: onPreview)
                }
            }
        }
    }
}

@MainActor
private struct RemoteSentImageThumbnail: View {
    let reference: RemoteFileReference
    let client: HostClient
    let single: Bool
    let onPreview: (RemoteDownloadedFile) -> Void

    @State private var thumbnail: UIImage?
    @State private var downloadedFile: RemoteDownloadedFile?
    @State private var loading = false
    @State private var failed = false
    @State private var previewTask: Task<Void, Never>?

    private var thumbnailCacheKey: String {
        "\(client.record.host.target.hostID)|\(reference.path)"
    }

    private var cachedImage: UIImage? {
        if let thumbnail { return thumbnail }
        if let mem = RemoteSentThumbnailCache.shared.image(for: thumbnailCacheKey) { return mem }
        return nil
    }

    var body: some View {
        Button {
            openPreview()
        } label: {
            Group {
                if let image = cachedImage {
                    if single {
                        Image(uiImage: image)
                            .resizable()
                            .scaledToFit()
                            .frame(maxWidth: 220, maxHeight: 220)
                            .clipShape(RoundedRectangle(cornerRadius: 16, style: .continuous))
                    } else {
                        Image(uiImage: image)
                            .resizable()
                            .scaledToFill()
                            .frame(width: 112, height: 112)
                            .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
                    }
                } else {
                    ZStack {
                        RoundedRectangle(cornerRadius: single ? 16 : 12, style: .continuous)
                            .fill(Color.secondary.opacity(0.12))
                            .frame(width: single ? 168 : 112, height: single ? 132 : 112)
                        VStack(spacing: 6) {
                            if loading {
                                ProgressView().controlSize(.small)
                            } else {
                                Image(systemName: failed ? "photo.badge.exclamationmark" : "photo")
                                    .font(.title3)
                                    .foregroundStyle(.secondary)
                            }
                            Text(reference.label)
                                .font(.caption2)
                                .foregroundStyle(.secondary)
                                .lineLimit(1)
                                .truncationMode(.middle)
                                .padding(.horizontal, 10)
                        }
                    }
                }
            }
            .overlay(
                RoundedRectangle(cornerRadius: single ? 16 : 12, style: .continuous)
                    .strokeBorder(Color.primary.opacity(0.08), lineWidth: 0.75)
            )
        }
        .buttonStyle(.borderless)
        .onDisappear {
            previewTask?.cancel()
            previewTask = nil
        }
        .task(id: "\(client.record.host.target.hostID):\(reference.path):\(client.ready)") {
            await loadThumbnailIfNeeded()
        }
    }

    private func loadThumbnailIfNeeded() async {
        let key = thumbnailCacheKey
        if let cached = client.cachedDownloadedFile(path: reference.path) {
            downloadedFile = cached
            if thumbnail == nil {
                if let mem = RemoteSentThumbnailCache.shared.image(for: key) {
                    thumbnail = mem
                } else {
                    let localPath = cached.localURL.path
                    if let decoded = await Task.detached(priority: .userInitiated, operation: {
                        downsampleImage(atPath: localPath, maxPixelSize: 480)
                    }).value {
                        RemoteSentThumbnailCache.shared.store(decoded, for: key)
                        thumbnail = decoded
                    }
                }
            }
            return
        }
        guard client.ready, !loading else { return }
        loading = true
        failed = false
        defer { loading = false }
        do {
            let file = try await client.downloadRemoteFileToTemp(path: reference.path) { _ in }
            downloadedFile = file
            let localPath = file.localURL.path
            if let decoded = await Task.detached(priority: .userInitiated, operation: {
                downsampleImage(atPath: localPath, maxPixelSize: 480)
            }).value {
                RemoteSentThumbnailCache.shared.store(decoded, for: key)
                thumbnail = decoded
            }
        } catch {
            failed = true
        }
    }

    private func openPreview() {
        let key = thumbnailCacheKey
        if client.isImmutableUploadPath(reference.path),
           let existing = downloadedFile ?? client.cachedDownloadedFile(path: reference.path) {
            onPreview(existing)
            return
        }
        guard client.ready else {
            if let existing = downloadedFile ?? client.cachedDownloadedFile(path: reference.path) {
                onPreview(existing)
            }
            return
        }
        loading = true
        failed = false
        previewTask?.cancel()
        previewTask = Task {
            defer {
                loading = false
                previewTask = nil
            }
            do {
                let file = try await client.downloadRemoteFileToTemp(path: reference.path) { _ in }
                guard !Task.isCancelled else { return }
                downloadedFile = file
                let localPath = file.localURL.path
                if let decoded = await Task.detached(priority: .userInitiated, operation: {
                    downsampleImage(atPath: localPath, maxPixelSize: 480)
                }).value {
                    RemoteSentThumbnailCache.shared.store(decoded, for: key)
                    thumbnail = decoded
                }
                guard !Task.isCancelled else { return }
                onPreview(file)
            } catch {
                if !Task.isCancelled {
                    failed = true
                }
            }
        }
    }
}

@MainActor
private struct RemoteFileCardList: View {
    let references: [RemoteFileReference]
    let client: HostClient
    let onPreview: (RemoteDownloadedFile) -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            ForEach(references) { ref in
                RemoteFileCard(reference: ref, client: client, onPreview: onPreview)
            }
        }
    }
}

@MainActor
private struct RemoteFileCard: View {
    let reference: RemoteFileReference
    let client: HostClient
    let onPreview: (RemoteDownloadedFile) -> Void

    @State private var probeResult: RemoteFileProbeResult?
    @State private var downloading = false
    @State private var progress: Double = 0
    @State private var errorText: String?
    @State private var previewTask: Task<Void, Never>?

    private var effectiveProbe: RemoteFileProbeResult? {
        probeResult ?? client.cachedRemoteFileProbe(path: reference.path)
    }

    private var metadata: RemoteFileMetadata? {
        if case .found(let meta) = effectiveProbe {
            return meta
        }
        return nil
    }

    private var displayName: String {
        metadata?.name ?? (reference.path.replacingOccurrences(of: "\\", with: "/") as NSString).lastPathComponent
    }

    private var fileExtension: String {
        let ext = (displayName as NSString).pathExtension.lowercased()
        if !ext.isEmpty { return ext }
        return (reference.label as NSString).pathExtension.lowercased()
    }

    private var iconStyle: (symbol: String, color: Color) {
        switch fileExtension {
        case "pdf":
            return ("doc.richtext.fill", .red)
        case "png", "jpg", "jpeg", "gif", "webp", "heic", "svg":
            return ("photo.fill", .blue)
        case "mp4", "mov", "webm":
            return ("film.fill", .purple)
        case "mp3", "m4a", "wav":
            return ("waveform", .pink)
        case "zip", "tar", "gz", "tgz":
            return ("doc.zipper", .orange)
        case "xls", "xlsx", "csv":
            return ("tablecells.fill", .green)
        case "ppt", "pptx":
            return ("rectangle.fill.on.rectangle.fill", .orange)
        case "swift", "ts", "tsx", "js", "jsx", "py", "rs", "go", "json", "yaml", "yml", "sh", "sql", "html", "xml":
            return ("chevron.left.forwardslash.chevron.right", .indigo)
        default:
            return ("doc.text.fill", .blue)
        }
    }

    private var formattedSize: String {
        guard let bytes = metadata?.size else { return "" }
        return ByteCountFormatter.string(fromByteCount: bytes, countStyle: .file)
    }

    var body: some View {
        ZStack(alignment: .leading) {
            switch effectiveProbe {
            case .found:
                cardContent
            case .missing:
                EmptyView()
            case nil, .unavailable:
                if reference.explicit {
                    cardContent
                } else {
                    // Keep a concrete zero-impact node so SwiftUI reliably fires .task.
                    Color.clear
                        .frame(width: 1, height: 1)
                        .accessibilityHidden(true)
                }
            }
        }
        .onDisappear {
            previewTask?.cancel()
            previewTask = nil
        }
        .task(id: "\(reference.path):\(client.ready)") {
            guard client.ready else { return }
            if case .found = probeResult { return }
            if case .missing = probeResult { return }
            probeResult = await client.probeRemoteFile(path: reference.path)
        }
    }

    private var cardContent: some View {
        VStack(alignment: .leading, spacing: 4) {
            Button {
                openPreview()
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
                        Text(displayName)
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
                            if downloading {
                                Text("· \(Int(progress * 100))%")
                                    .foregroundStyle(Color.blue)
                            } else {
                                Text("· 点击预览")
                            }
                        }
                        .font(.caption)
                        .foregroundStyle(.secondary)
                        .lineLimit(1)
                    }
                    Spacer(minLength: 4)
                    if downloading {
                        ProgressView(value: progress)
                            .progressViewStyle(.circular)
                            .controlSize(.small)
                    } else {
                        Image(systemName: "eye")
                            .font(.subheadline.weight(.medium))
                            .foregroundStyle(.secondary)
                    }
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
            .disabled(downloading || !client.ready)

            if let errorText {
                Text(errorText)
                    .font(.caption2)
                    .foregroundStyle(.red)
                    .padding(.leading, 6)
            }
        }
    }

    private func openPreview() {
        guard !downloading else { return }
        let targetPath = metadata?.path ?? reference.path
        if let cached = client.cachedDownloadedFile(path: targetPath) ?? client.cachedDownloadedFile(path: reference.path) {
            onPreview(cached)
            return
        }
        downloading = true
        progress = 0.02
        errorText = nil
        previewTask?.cancel()
        previewTask = Task {
            defer { previewTask = nil }
            do {
                let downloaded = try await client.downloadRemoteFileToTemp(path: targetPath) { pct in
                    progress = pct
                }
                guard !Task.isCancelled else {
                    downloading = false
                    return
                }
                if let refreshed = client.cachedRemoteFileProbe(path: targetPath) {
                    probeResult = refreshed
                }
                downloading = false
                onPreview(downloaded)
            } catch {
                downloading = false
                if !Task.isCancelled {
                    errorText = "预览加载失败，请重试"
                }
            }
        }
    }
}

func fileCardIconStyle(forExtension fileExtension: String) -> (symbol: String, color: Color) {
    switch fileExtension.lowercased() {
    case "pdf":
        return ("doc.richtext.fill", .red)
    case "png", "jpg", "jpeg", "gif", "webp", "heic", "svg":
        return ("photo.fill", .blue)
    case "mp4", "mov", "webm":
        return ("film.fill", .purple)
    case "mp3", "m4a", "wav":
        return ("waveform", .pink)
    case "zip", "tar", "gz", "tgz":
        return ("doc.zipper", .orange)
    case "xls", "xlsx", "csv":
        return ("tablecells.fill", .green)
    case "ppt", "pptx":
        return ("rectangle.fill.on.rectangle.fill", .orange)
    case "swift", "ts", "tsx", "js", "jsx", "py", "rs", "go", "json", "yaml", "yml", "sh", "sql", "html", "xml":
        return ("chevron.left.forwardslash.chevron.right", .indigo)
    default:
        return ("doc.text.fill", .blue)
    }
}

@MainActor
struct RemoteFilePreviewSheet: View {
    let file: RemoteDownloadedFile
    @Environment(\.dismiss) private var dismiss
    @State private var exporting = false
    @State private var savingToPhotos = false
    @State private var statusBanner: (text: String, isError: Bool)?
    @State private var showRawMarkdown = false
    @State private var copiedText = false
    @State private var loadedTextContent: String?
    @State private var loadedImage: UIImage?
    @State private var loadedMarkdownChunks: [String] = []
    @State private var loadedPlainChunks: [String] = []
    @State private var contentLoaded = false

    private var fileExtension: String {
        (file.name as NSString).pathExtension.lowercased()
    }

    private var isMarkdownFile: Bool {
        fileExtension == "md" || fileExtension == "markdown"
    }

    private var isSvgFile: Bool {
        file.isSvg
    }

    private var isPlainTextOrCodeFile: Bool {
        let exts: Set<String> = [
            "txt", "json", "swift", "ts", "tsx", "js", "jsx", "py", "rs", "go",
            "sh", "yaml", "yml", "xml", "csv", "log", "html", "htm", "css", "sql",
            "toml", "ini", "conf", "env", "c", "h", "cpp", "hpp", "java", "kt",
        ]
        return exts.contains(fileExtension) || file.mimeType.lowercased().hasPrefix("text/")
    }

    private var isInlineTextCandidate: Bool {
        let maxBytes: Int64 = isSvgFile ? 2 * 1024 * 1024 : 4 * 1024 * 1024
        return file.size <= maxBytes && (isMarkdownFile || isSvgFile || isPlainTextOrCodeFile)
    }

    private var inlineTextContent: String? { loadedTextContent }

    private var inlineImage: UIImage? { loadedImage }

    nonisolated private static func splitPlainTextChunks(_ text: String) -> [String] {
        let normalized = text.replacingOccurrences(of: "\r\n", with: "\n")
        let lines = normalized.components(separatedBy: "\n")
        var out: [String] = []
        var buf = ""
        var count = 0
        for rawLine in lines {
            if rawLine.count > 1800 {
                if !buf.isEmpty {
                    out.append(buf)
                    buf = ""
                    count = 0
                }
                var idx = rawLine.startIndex
                while idx < rawLine.endIndex {
                    let end = rawLine.index(idx, offsetBy: 1800, limitedBy: rawLine.endIndex) ?? rawLine.endIndex
                    out.append(String(rawLine[idx..<end]))
                    idx = end
                }
                continue
            }
            if count >= 30 || (!buf.isEmpty && buf.count + rawLine.count > 1800) {
                out.append(buf)
                buf = ""
                count = 0
            }
            if !buf.isEmpty { buf.append("\n") }
            buf.append(rawLine)
            count += 1
        }
        if !buf.isEmpty || out.isEmpty { out.append(buf) }
        return out
    }

    private var sizeLabel: String {
        ByteCountFormatter.string(fromByteCount: file.size, countStyle: .file)
    }

    var body: some View {
        NavigationStack {
            VStack(spacing: 0) {
                previewBody
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                    .background(Color(uiColor: .systemGroupedBackground))

                VStack(spacing: 10) {
                    if let statusBanner {
                        HStack(spacing: 6) {
                            Image(systemName: statusBanner.isError ? "exclamationmark.circle.fill" : "checkmark.circle.fill")
                            Text(statusBanner.text)
                        }
                        .font(.caption.weight(.medium))
                        .foregroundStyle(statusBanner.isError ? Color.red : Color.green)
                    }

                    HStack(spacing: 10) {
                        Button {
                            UIImpactFeedbackGenerator(style: .light).impactOccurred()
                            exporting = true
                        } label: {
                            Label("下载到“文件”", systemImage: "arrow.down.circle.fill")
                                .font(.subheadline.weight(.semibold))
                                .foregroundStyle(.white)
                                .frame(maxWidth: .infinity)
                                .frame(height: 44)
                                .background(Color.blue, in: Capsule())
                        }
                        .buttonStyle(.plain)

                        if file.isImage || file.isVideo {
                            Button {
                                UIImpactFeedbackGenerator(style: .light).impactOccurred()
                                saveToPhotos()
                            } label: {
                                Label(savingToPhotos ? "保存中…" : "存到相册", systemImage: "photo.badge.arrow.down")
                                    .font(.subheadline.weight(.semibold))
                                    .foregroundStyle(Color.blue)
                                    .frame(maxWidth: .infinity)
                                    .frame(height: 44)
                                    .background(Color.blue.opacity(0.12), in: Capsule())
                            }
                            .buttonStyle(.plain)
                            .disabled(savingToPhotos)
                        } else if let textContent = inlineTextContent {
                            Button {
                                UIImpactFeedbackGenerator(style: .light).impactOccurred()
                                UIPasteboard.general.string = textContent
                                copiedText = true
                                statusBanner = ("已复制全文到剪贴板", false)
                                Task {
                                    try? await Task.sleep(for: .seconds(1.5))
                                    copiedText = false
                                }
                            } label: {
                                Label(copiedText ? "已复制" : "复制全文", systemImage: copiedText ? "checkmark" : "doc.on.doc")
                                    .font(.subheadline.weight(.semibold))
                                    .foregroundStyle(Color.blue)
                                    .frame(maxWidth: .infinity)
                                    .frame(height: 44)
                                    .background(Color.blue.opacity(0.12), in: Capsule())
                            }
                            .buttonStyle(.plain)
                        }
                    }

                    Text("当前仅临时预览，点击上方按钮才会保存到手机本地")
                        .font(.caption2)
                        .foregroundStyle(.secondary)
                }
                .padding(.horizontal, 16)
                .padding(.top, 12)
                .padding(.bottom, 16)
                .background(.ultraThinMaterial)
                .overlay(alignment: .top) { Divider() }
            }
            .navigationTitle(file.name)
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .topBarLeading) {
                    Button("关闭") { dismiss() }
                }
                ToolbarItem(placement: .topBarTrailing) {
                    HStack(spacing: 12) {
                        if (isMarkdownFile || isSvgFile) && inlineTextContent != nil {
                            Button(showRawMarkdown ? "渲染" : "源码") {
                                showRawMarkdown.toggle()
                            }
                            .font(.caption.weight(.medium))
                        } else {
                            Text(sizeLabel)
                                .font(.caption)
                                .foregroundStyle(.secondary)
                        }
                        ShareLink(item: file.localURL) {
                            Image(systemName: "square.and.arrow.up")
                        }
                        .accessibilityLabel("分享文件")
                    }
                }
            }
            .sheet(isPresented: $exporting) {
                DocumentExportPicker(url: file.localURL) { saved in
                    if saved {
                        statusBanner = ("已保存到本地“文件”", false)
                    }
                }
            }
            .task(id: file.localURL) {
                contentLoaded = false
                loadedTextContent = nil
                loadedImage = nil
                loadedMarkdownChunks = []
                loadedPlainChunks = []
                let targetURL = file.localURL
                let wantText = isInlineTextCandidate
                let wantMarkdown = isMarkdownFile
                let wantImage = file.isImage && file.size <= 25 * 1024 * 1024
                if wantText {
                    let result: (text: String?, mdChunks: [String], plainChunks: [String]) = await Task.detached(priority: .userInitiated) {
                        guard let data = try? Data(contentsOf: targetURL),
                              let text = String(data: data, encoding: .utf8) else {
                            return (nil, [], [])
                        }
                        let mdChunks = wantMarkdown ? LocalMarkdown.splitMarkdownChunks(text) : []
                        let plainChunks = Self.splitPlainTextChunks(text)
                        return (text, mdChunks, plainChunks)
                    }.value
                    loadedTextContent = result.text
                    loadedMarkdownChunks = result.mdChunks
                    loadedPlainChunks = result.plainChunks
                } else if wantImage {
                    let path = targetURL.path
                    loadedImage = await Task.detached(priority: .userInitiated) {
                        downsampleImage(atPath: path, maxPixelSize: 2400)
                    }.value
                }
                contentLoaded = true
            }
        }
    }

    @ViewBuilder
    private var previewBody: some View {
        if !contentLoaded && (isInlineTextCandidate || (file.isImage && file.size <= 25 * 1024 * 1024)) {
            ProgressView()
                .frame(maxWidth: .infinity, maxHeight: .infinity)
        } else if isSvgFile, let svgContent = inlineTextContent, !showRawMarkdown {
            SvgPreviewWebView(svgContent: svgContent)
        } else if inlineTextContent != nil {
            ScrollView {
                LazyVStack(alignment: .leading, spacing: 8) {
                    if isMarkdownFile && !showRawMarkdown {
                        ForEach(Array(loadedMarkdownChunks.enumerated()), id: \.offset) { _, chunk in
                            LocalMarkdown(text: chunk)
                                .frame(maxWidth: .infinity, alignment: .leading)
                        }
                    } else {
                        ForEach(Array(loadedPlainChunks.enumerated()), id: \.offset) { _, chunk in
                            Text(chunk)
                                .font(.system(.footnote, design: .monospaced))
                                .foregroundStyle(.primary)
                                .textSelection(.enabled)
                                .frame(maxWidth: .infinity, alignment: .leading)
                        }
                    }
                }
                .padding(.horizontal, 18)
                .padding(.vertical, 16)
            }
            .background(Color(uiColor: .secondarySystemGroupedBackground))
        } else if let image = inlineImage {
            ZoomableImagePreview(image: image)
        } else {
            QuickLookPreviewView(url: file.localURL)
        }
    }

    private func saveToPhotos() {
        guard !savingToPhotos else { return }
        savingToPhotos = true
        statusBanner = nil
        let targetURL = file.localURL
        let isVideo = file.isVideo
        Task {
            let status = await PHPhotoLibrary.requestAuthorization(for: .addOnly)
            guard status == .authorized || status == .limited else {
                savingToPhotos = false
                statusBanner = ("请在系统设置中允许访问相册", true)
                return
            }
            do {
                try await PHPhotoLibrary.shared().performChanges {
                    if isVideo {
                        PHAssetChangeRequest.creationRequestForAssetFromVideo(atFileURL: targetURL)
                    } else {
                        PHAssetChangeRequest.creationRequestForAssetFromImage(atFileURL: targetURL)
                    }
                }
                savingToPhotos = false
                statusBanner = ("已保存到系统相册", false)
            } catch {
                savingToPhotos = false
                statusBanner = ("保存到相册失败，请改用“下载到文件”", true)
            }
        }
    }
}

@MainActor
private struct SvgPreviewWebView: UIViewRepresentable {
    let svgContent: String
    @Environment(\.colorScheme) private var colorScheme

    func makeUIView(context: Context) -> WKWebView {
        let config = WKWebViewConfiguration()
        config.defaultWebpagePreferences.allowsContentJavaScript = false
        let webView = WKWebView(frame: .zero, configuration: config)
        webView.isOpaque = false
        webView.backgroundColor = .clear
        webView.scrollView.backgroundColor = .clear
        webView.scrollView.minimumZoomScale = 1.0
        webView.scrollView.maximumZoomScale = 5.0
        return webView
    }

    func updateUIView(_ webView: WKWebView, context: Context) {
        let isDark = colorScheme == .dark
        let bgHex = isDark ? "#181A1F" : "#FFFFFF"
        let pageHex = isDark ? "#101216" : "#F4F5F7"
        let html = """
        <!DOCTYPE html><html><head><meta charset="utf-8">
        <meta name="viewport" content="width=device-width, initial-scale=1.0, maximum-scale=5.0, user-scalable=yes">
        <style>
        html,body{margin:0;padding:16px;width:100%;min-height:100%;box-sizing:border-box;background:\(pageHex);display:flex;align-items:center;justify-content:center;}
        .stage{background:\(bgHex);border-radius:14px;padding:16px;box-shadow:0 2px 12px rgba(0,0,0,0.08);max-width:100%;box-sizing:border-box;display:flex;align-items:center;justify-content:center;}
        svg{max-width:100%;height:auto;display:block;}
        </style></head><body><div class="stage">\(svgContent)</div></body></html>
        """
        if context.coordinator.lastHTML != html {
            context.coordinator.lastHTML = html
            webView.loadHTMLString(html, baseURL: nil)
        }
    }

    func makeCoordinator() -> Coordinator { Coordinator() }
    final class Coordinator { var lastHTML: String? }
}

private struct ZoomableImagePreview: UIViewRepresentable {
    let image: UIImage

    func makeUIView(context: Context) -> ZoomableImageScrollView {
        let scrollView = ZoomableImageScrollView()
        scrollView.setImage(image)
        return scrollView
    }

    func updateUIView(_ uiView: ZoomableImageScrollView, context: Context) {
        uiView.setImage(image)
    }
}

private final class ZoomableImageScrollView: UIScrollView, UIScrollViewDelegate {
    private let imageView = UIImageView()
    private var lastBoundsSize: CGSize = .zero

    override init(frame: CGRect) {
        super.init(frame: frame)
        delegate = self
        minimumZoomScale = 1
        maximumZoomScale = 6
        bouncesZoom = true
        showsHorizontalScrollIndicator = false
        showsVerticalScrollIndicator = false
        backgroundColor = .clear
        contentInsetAdjustmentBehavior = .never

        imageView.contentMode = .scaleAspectFit
        imageView.clipsToBounds = true
        addSubview(imageView)

        let doubleTap = UITapGestureRecognizer(target: self, action: #selector(handleDoubleTap(_:)))
        doubleTap.numberOfTapsRequired = 2
        addGestureRecognizer(doubleTap)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    func setImage(_ image: UIImage) {
        guard imageView.image !== image else { return }
        imageView.image = image
        lastBoundsSize = .zero
        setNeedsLayout()
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        guard bounds.width > 0, bounds.height > 0 else { return }
        if bounds.size != lastBoundsSize {
            lastBoundsSize = bounds.size
            resetZoomAndFit()
        } else {
            centerImageView()
        }
    }

    private func resetZoomAndFit() {
        let padding: CGFloat = 12
        let availableWidth = max(bounds.width - padding * 2, 1)
        let availableHeight = max(bounds.height - padding * 2, 1)
        let fittedSize: CGSize
        if let image = imageView.image, image.size.width > 0, image.size.height > 0 {
            let scale = min(availableWidth / image.size.width, availableHeight / image.size.height)
            fittedSize = CGSize(width: image.size.width * scale, height: image.size.height * scale)
        } else {
            fittedSize = CGSize(width: availableWidth, height: availableHeight)
        }

        zoomScale = 1
        imageView.transform = .identity
        imageView.frame = CGRect(origin: .zero, size: fittedSize)
        contentSize = fittedSize
        contentOffset = .zero
        centerImageView()
    }

    private func centerImageView() {
        let offsetX = max((bounds.width - contentSize.width) * 0.5, 0)
        let offsetY = max((bounds.height - contentSize.height) * 0.5, 0)
        imageView.center = CGPoint(
            x: contentSize.width * 0.5 + offsetX,
            y: contentSize.height * 0.5 + offsetY
        )
    }

    func viewForZooming(in scrollView: UIScrollView) -> UIView? {
        imageView
    }

    func scrollViewDidZoom(_ scrollView: UIScrollView) {
        centerImageView()
    }

    @objc private func handleDoubleTap(_ recognizer: UITapGestureRecognizer) {
        if zoomScale > minimumZoomScale + 0.05 {
            setZoomScale(minimumZoomScale, animated: true)
            return
        }
        let targetScale: CGFloat = 2.5
        let location = recognizer.location(in: imageView)
        let width = bounds.width / targetScale
        let height = bounds.height / targetScale
        let rect = CGRect(
            x: location.x - width * 0.5,
            y: location.y - height * 0.5,
            width: width,
            height: height
        )
        zoom(to: rect, animated: true)
    }
}

private struct QuickLookPreviewView: UIViewControllerRepresentable {
    let url: URL

    func makeCoordinator() -> Coordinator {
        Coordinator(url: url)
    }

    func makeUIViewController(context: Context) -> QLPreviewController {
        let controller = QLPreviewController()
        controller.dataSource = context.coordinator
        return controller
    }

    func updateUIViewController(_ uiViewController: QLPreviewController, context: Context) {
        if context.coordinator.url != url {
            context.coordinator.url = url
            uiViewController.reloadData()
        }
    }

    final class Coordinator: NSObject, QLPreviewControllerDataSource {
        var url: URL
        init(url: URL) { self.url = url }

        func numberOfPreviewItems(in controller: QLPreviewController) -> Int { 1 }
        func previewController(_ controller: QLPreviewController, previewItemAt index: Int) -> any QLPreviewItem {
            url as NSURL
        }
    }
}

private struct DocumentExportPicker: UIViewControllerRepresentable {
    let url: URL
    let onComplete: @MainActor (Bool) -> Void

    func makeCoordinator() -> Coordinator {
        Coordinator(onComplete: onComplete)
    }

    func makeUIViewController(context: Context) -> UIDocumentPickerViewController {
        let picker = UIDocumentPickerViewController(forExporting: [url], asCopy: true)
        picker.delegate = context.coordinator
        return picker
    }

    func updateUIViewController(_ uiViewController: UIDocumentPickerViewController, context: Context) {}

    final class Coordinator: NSObject, UIDocumentPickerDelegate {
        let onComplete: @MainActor (Bool) -> Void
        init(onComplete: @escaping @MainActor (Bool) -> Void) { self.onComplete = onComplete }

        func documentPicker(_ controller: UIDocumentPickerViewController, didPickDocumentsAt urls: [URL]) {
            onComplete(!urls.isEmpty)
        }

        func documentPickerWasCancelled(_ controller: UIDocumentPickerViewController) {
            onComplete(false)
        }
    }
}

import PhotosUI
import SwiftUI
import UIKit

/// The phone-only mode: no account, no computer, no relay.
struct LocalView: View {
    @Bindable var agent: LocalAgent
    @State private var draft = ""
    @State private var configuring = false
    @State private var sidebarVisible = false
    /// False while the reader is looking further up; then streaming must not
    /// yank the transcript back down.
    @State private var followsLatest = true
    @State private var viewport: CGFloat = 0
    @State private var picked: [PhotosPickerItem] = []
    @State private var attachments: [UIImage] = []
    @State private var speech = SpeechInput()
    @State private var appearance = false
    @State private var settingsPresented = false
    @State private var viewing: String?
    @AppStorage("localAccent") private var accent = 0

    private var tint: Color {
        switch accent {
        case 1: return .green
        case 2: return .orange
        case 3: return .purple
        default: return .accentColor
        }
    }
    @FocusState private var focused: Bool
    @Environment(\.scenePhase) private var phase
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    /// One motion for the drawer, matching the remote tab's: the scrim fades
    /// while the panel slides from the leading edge and fades with it.
    private var drawerAnimation: Animation? {
        reduceMotion ? nil : .timingCurve(0.22, 1, 0.36, 1, duration: 0.3)
    }

    var body: some View {
        GeometryReader { geo in
            let drawerWidth = min(geo.size.width * 0.82, 360)
            ZStack(alignment: .leading) {
                NavigationStack {
                    VStack(spacing: 0) {
                        if !agent.ready {
                            setup
                        } else {
                            transcript
                        }
                        if let approval = agent.approval { approvalCard(approval) }
                        composer
                    }
                    .simultaneousGesture(DragGesture(minimumDistance: 24).onEnded { value in
                        // Only a drag that starts at the left edge opens the drawer.
                        if !sidebarVisible, value.startLocation.x < 28, value.translation.width > 60 { open() }
                    })
                    .navigationTitle(agent.provider.model.isEmpty ? "本机" : agent.provider.model)
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .principal) {
                    Menu {
                        ForEach(agent.providers) { item in
                            Button {
                                agent.select(item.id)
                                tap()
                            } label: {
                                Label(item.model, systemImage: item.id == agent.selectedID ? "checkmark" : "circle")
                            }
                        }
                        Divider()
                        Button { configuring = true } label: { Label("管理服务商", systemImage: "slider.horizontal.3") }
                    } label: {
                        HStack(spacing: 4) {
                            Text(agent.provider.model.isEmpty ? "本机" : agent.provider.model)
                                .font(.headline).lineLimit(1)
                            Image(systemName: "chevron.down").font(.caption2)
                        }
                    }
                    .accessibilityIdentifier("localModelMenu")
                }
            }
            .toolbar {
                ToolbarItem(placement: .topBarTrailing) {
                    Menu {
                        Button { configuring = true } label: { Label("服务商", systemImage: "slider.horizontal.3") }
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
            .sheet(isPresented: $configuring) {
                LocalConfigView(agent: agent)
            }
            .sheet(isPresented: $settingsPresented) {
                MiaoSettingsView(showsArchived: false)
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
                    .onDisappear { speech.stop() }
                    .onChange(of: phase) { _, value in if value == .background { speech.stop() } }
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
                        close: close,
                        onSettings: { settingsPresented = true },
                        onProviders: { configuring = true },
                        onAppearance: { appearance = true }
                    )
                        .frame(width: drawerWidth)
                        .frame(maxHeight: .infinity)
                        .background(drawerSurface)
                        .clipShape(
                            UnevenRoundedRectangle(
                                topLeadingRadius: 0,
                                bottomLeadingRadius: 0,
                                bottomTrailingRadius: 18,
                                topTrailingRadius: 18,
                                style: .continuous
                            )
                        )
                        .shadow(color: .black.opacity(0.10), radius: 30, x: 10, y: 0)
                        .transition(
                            .asymmetric(
                                insertion: .move(edge: .leading),
                                removal: .move(edge: .leading)
                            )
                        )
                        .gesture(DragGesture().onEnded { value in
                            if value.translation.width < -60 { close() }
                        })
                }
            }
            .animation(drawerAnimation, value: sidebarVisible)
            .tint(tint)
        }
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

    /// Keep the newest content visible: no animation while streaming, so the
    /// text does not fight the scroll on every token.
    private func pin(_ proxy: ScrollViewProxy) {
        guard followsLatest else { return }
        proxy.scrollTo(bottom, anchor: .bottom)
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
            Spacer()
        }
        .padding()
        .frame(maxWidth: .infinity)
    }

    private var transcript: some View {
        ScrollViewReader { proxy in
            ScrollView {
                LazyVStack(alignment: .leading, spacing: 10) {
                    ForEach(agent.messages) { message in row(message) }
                    if agent.busy {
                        HStack(spacing: 8) { ProgressView(); Text("正在处理…").font(.footnote).foregroundStyle(.secondary) }
                    }
                    if let error = agent.error {
                        VStack(alignment: .leading, spacing: 6) {
                            Text(error).font(.footnote).foregroundStyle(.red).textSelection(.enabled)
                            Button { agent.retryLast() } label: {
                                Label("重试", systemImage: "arrow.clockwise").font(.footnote)
                            }
                            .disabled(agent.busy)
                        }
                        .padding(8)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .background(Color.red.opacity(0.08), in: RoundedRectangle(cornerRadius: 8))
                    }
                    // A real anchor at the end scrolls past the last bubble, which
                    // anchoring to a message cannot do while it grows.
                    Color.clear.frame(height: 1).id(bottom)
                        .background(GeometryReader { geo in
                            Color.clear
                                .onChange(of: geo.frame(in: .named("transcript")).minY) { _, y in
                                    guard viewport > 0 else { return }
                                    // Visible while the anchor sits inside the
                                    // scroll viewport.
                                    followsLatest = y <= viewport
                                }
                        })
                }
                .padding(.horizontal).padding(.vertical, 12)
                .animation(.spring(response: 0.34, dampingFraction: 0.8), value: agent.messages.count)
            }
            .background(Color(.systemBackground))
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .coordinateSpace(name: "transcript")
            .scrollDismissesKeyboard(.interactively)
            .onTapGesture { focused = false }
            .onChange(of: agent.messages.count) { _, _ in pin(proxy) }
            .onChange(of: agent.messages.last?.text) { _, _ in pin(proxy) }
            .onChange(of: focused) { _, _ in
                followsLatest = true
                pin(proxy)
            }
            .onAppear { pin(proxy) }
            .overlay(alignment: .bottomTrailing) {
                if !followsLatest {
                    Button {
                        followsLatest = true
                        pin(proxy)
                    } label: {
                        Label("跳到最新", systemImage: "arrow.down")
                            .font(.footnote).padding(.horizontal, 10).padding(.vertical, 6)
                            .background(.thinMaterial, in: Capsule())
                    }
                    .padding(.trailing, 12).padding(.bottom, 12)
                    .accessibilityIdentifier("localJumpLatest")
                }
            }
            .background(GeometryReader { geo in
                Color.clear.onAppear { viewport = geo.size.height }
                    .onChange(of: geo.size.height) { _, value in viewport = value }
            })
        }
    }

    @ViewBuilder private func row(_ message: LocalMessage) -> some View {
        switch message.role {
        case .user:
            HStack { Spacer(minLength: 40)
                VStack(alignment: .trailing, spacing: 6) {
                    if !message.images.isEmpty {
                        HStack(spacing: 6) {
                            ForEach(message.images.prefix(4), id: \.self) { encoded in
                                if let data = Data(base64Encoded: encoded), let image = UIImage(data: data) {
                                    Image(uiImage: image).resizable().scaledToFill()
                                        .frame(width: 64, height: 64)
                                        .clipShape(RoundedRectangle(cornerRadius: 8))
                                        .onTapGesture { viewing = encoded }
                                }
                            }
                        }
                    }
                    if !message.text.isEmpty {
                        Text(message.text).padding(10)
                            .foregroundStyle(.white)
                            .background(Color.blue, in: RoundedRectangle(cornerRadius: 18, style: .continuous))
                            .contextMenu {
                                Button {
                                    if let text = agent.rewind(before: message.id) {
                                        draft = text
                                        focused = true
                                    }
                                } label: { Label("编辑后重发", systemImage: "pencil") }
                            }
                    }
                }
            }
            .background(Color(.systemBackground))
            .transition(
                .asymmetric(
                    insertion: .scale(scale: 0.55, anchor: .bottomTrailing)
                        .combined(with: .opacity)
                        .combined(with: .move(edge: .bottom)),
                    removal: .opacity
                )
            )
        case .assistant:
            HStack(alignment: .top, spacing: 0) {
                LocalMarkdown(text: message.text)
                    .padding(12)
                    .background(Color.secondary.opacity(0.14), in: RoundedRectangle(cornerRadius: 18, style: .continuous))
                Spacer(minLength: 40)
            }
            .background(Color(.systemBackground))
            .transition(.opacity)
            .contextMenu {
                    Button { UIPasteboard.general.string = message.text } label: {
                        Label("复制回答", systemImage: "doc.on.doc")
                    }
                    if message.id == agent.messages.last(where: { $0.role == .assistant })?.id {
                        Button { agent.retryLast() } label: {
                            Label("重新生成", systemImage: "arrow.clockwise")
                        }
                    }
                }
        case .tool:
            ToolRow(message: message)
        }
    }

    private var composer: some View {
        VStack(spacing: 6) {
            if speech.active {
                VoiceInputPanel(speech: speech, tint: tint,
                                onCancel: cancelDictation, onFinish: finishDictation)
                    .transition(.move(edge: .bottom).combined(with: .opacity))
            }
            VoiceInputNotice(speech: speech)
            if !attachments.isEmpty {
                ScrollView(.horizontal, showsIndicators: false) {
                    HStack(spacing: 8) {
                        ForEach(Array(attachments.enumerated()), id: \.offset) { index, image in
                            Image(uiImage: image)
                                .resizable().scaledToFill()
                                .frame(width: 56, height: 56)
                                .clipShape(RoundedRectangle(cornerRadius: 8))
                                .overlay(alignment: .topTrailing) {
                                    Button { attachments.remove(at: index) } label: {
                                        Image(systemName: "xmark.circle.fill").foregroundStyle(.white, .black.opacity(0.5))
                                    }.padding(2)
                                }
                        }
                    }
                    .padding(.horizontal, 12)
                }
            }
            HStack(alignment: .bottom, spacing: 8) {
                PhotosPicker(selection: $picked, maxSelectionCount: 4, matching: .images) {
                    Image(systemName: "plus")
                        .font(.system(size: 17, weight: .medium))
                        .frame(width: 30, height: 30)
                }
                .accessibilityIdentifier("localAttach")
                .accessibilityLabel("添加图片")

                TextField("说点什么…", text: $draft, axis: .vertical)
                    .lineLimit(1...5)
                    .textFieldStyle(.plain)
                    .focused($focused)
                    .disabled(!agent.ready || speech.active)
                    .accessibilityIdentifier("localInput")

                if agent.busy {
                    Button { tap(); agent.stop() } label: {
                        Image(systemName: "stop.circle.fill").font(.title2)
                    }
                    .accessibilityIdentifier("localStop")
                    .accessibilityLabel("停止生成")
                } else if !speech.active,
                          draft.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty,
                          attachments.isEmpty {
                    SpeechMicButton(speech: speech, identifier: "localDictate", action: startDictation)
                } else if !speech.active {
                    Button { send() } label: {
                        Image(systemName: "arrow.up.circle.fill").font(.title2)
                    }
                    .disabled(!agent.ready)
                    .accessibilityIdentifier("localSend")
                    .accessibilityLabel("发送")
                }
            }
            .padding(8)
            .background(drawerSurface, in: RoundedRectangle(cornerRadius: 24, style: .continuous))
            .overlay(
                RoundedRectangle(cornerRadius: 24, style: .continuous)
                    .strokeBorder(Color.primary.opacity(0.06))
            )
        }
        .padding(.horizontal, 12).padding(.vertical, 8)
        .animation(.snappy(duration: 0.22), value: speech.active)
        .onChange(of: picked) { _, items in
            Task {
                var loaded: [UIImage] = []
                for item in items {
                    if let data = try? await item.loadTransferable(type: Data.self), let image = UIImage(data: data) {
                        loaded.append(image)
                    }
                }
                attachments = Array(loaded.prefix(4))
            }
        }
    }

    /// Recognition only fills the draft; sending stays an explicit action.
    private func startDictation() {
        focused = false
        UIImpactFeedbackGenerator(style: .light).impactOccurred()
        Task { await speech.start(text: draft, locale: speech.localeIdentifier) { expected, value in
            // An edit while listening wins: the next partial result must not
            // overwrite what the operator typed.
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

    private func tap() {
        UIImpactFeedbackGenerator(style: .light).impactOccurred()
    }

    private func send() {
        // Sending ends listening first: otherwise a late partial result would
        // land in the draft that was just cleared.
        speech.stop()
        let text = draft
        let images = attachments
        draft = ""
        attachments = []
        picked = []
        tap()
        agent.send(text, images: images)
        // A focused field can commit its keyboard composition after the button
        // action and write the text back; clear again once that lands.
        DispatchQueue.main.async { draft = "" }
    }
}

private struct LocalConfigView: View {
    @Bindable var agent: LocalAgent
    @Environment(\.dismiss) private var dismiss
    @State private var editing: LocalProvider?
    @State private var mcp = ""

    var body: some View {
        NavigationStack {
            List {
                Section {
                    ForEach(agent.providers) { item in
                        Button {
                            editing = item
                        } label: {
                            HStack {
                                VStack(alignment: .leading, spacing: 2) {
                                    Text(item.name.isEmpty ? item.model : item.name).foregroundStyle(.primary)
                                    Text(item.model).font(.caption).foregroundStyle(.secondary)
                                }
                                Spacer()
                                if agent.selectedID == item.id {
                                    Image(systemName: "checkmark").foregroundStyle(Color.accentColor)
                                }
                            }
                        }
                        .swipeActions {
                            Button(role: .destructive) { agent.remove(item.id) } label: { Label("删除", systemImage: "trash") }
                            Button { agent.select(item.id) } label: { Label("使用", systemImage: "checkmark") }
                        }
                    }
                } header: {
                    Text("服务商")
                } footer: {
                    Text("点一条进行编辑；左滑可以删除或设为当前使用。密钥只保存在这台手机上。")
                }
                Section {
                    Button { editing = LocalProvider() } label: { Label("添加服务商", systemImage: "plus") }
                }
                Section {
                    TextField("MCP 服务地址（可选）", text: $mcp)
                        .textInputAutocapitalization(.never).autocorrectionDisabled().keyboardType(.URL)
                        .accessibilityIdentifier("mcpURL")
                    Button("保存并连接") { Task { await agent.setMCP(mcp) } }
                        .disabled(mcp == (agent.mcpURL ?? ""))
                    if let error = agent.mcpError {
                        Text(error).font(.footnote).foregroundStyle(.red)
                    } else if !agent.mcpURL.isNilOrEmpty {
                        Text("已连接：\(agent.mcpURL ?? "")").font(.footnote).foregroundStyle(.secondary)
                    }
                } header: {
                    Text("MCP 工具")
                } footer: {
                    Text("填一个走 HTTP 的 MCP 服务器地址；iOS 上没有 stdio 传输。")
                }
            }
            .navigationTitle("本机服务商")
            .navigationBarTitleDisplayMode(.inline)
            .onAppear { mcp = agent.mcpURL ?? "" }
            .toolbar { ToolbarItem(placement: .confirmationAction) { Button("完成") { dismiss() } } }
            .sheet(item: $editing) { item in ProviderEditor(agent: agent, item: item) }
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

private struct SessionDrawer: View {
    @Bindable var agent: LocalAgent
    var close: () -> Void
    var onSettings: () -> Void
    var onProviders: () -> Void
    var onAppearance: () -> Void
    @State private var renaming: LocalSession?
    @State private var title = ""
    @State private var query = ""
    @State private var searching = false

    private var shown: [LocalSession] {
        let term = query.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !term.isEmpty else { return agent.sessions }
        return agent.sessions.filter { session in
            session.title.localizedCaseInsensitiveContains(term)
                || session.messages.contains { $0.text.localizedCaseInsensitiveContains(term) }
        }
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack(alignment: .center) {
                Text("miao")
                    .font(.system(size: 30, weight: .bold))
                Spacer()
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
                    TextField("搜索会话", text: $query)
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
            }
            .padding(.horizontal, 8)

            Divider()
                .padding(.horizontal, 20)
                .padding(.vertical, 10)

            ScrollView {
                LazyVStack(alignment: .leading, spacing: 2) {
                    ForEach(shown) { item in
                        Button {
                            agent.selectSession(item.id)
                            close()
                        } label: {
                            HStack(spacing: 8) {
                                Text(item.title.isEmpty ? "新会话" : item.title)
                                    .lineLimit(1)
                                Spacer(minLength: 8)
                                if item.id == agent.currentID {
                                    Image(systemName: "checkmark")
                                        .foregroundStyle(Color.blue)
                                }
                            }
                            .padding(.horizontal, 12)
                            .padding(.vertical, 11)
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .background(
                                item.id == agent.currentID ? Color.primary.opacity(0.08) : .clear,
                                in: RoundedRectangle(cornerRadius: 10, style: .continuous)
                            )
                            .contentShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
                        }
                        .buttonStyle(.plain)
                        .contextMenu {
                            Button { renaming = item; title = item.title } label: {
                                Label("重命名", systemImage: "pencil")
                            }
                            Button(role: .destructive) { agent.deleteSession(item.id) } label: {
                                Label("删除", systemImage: "trash")
                            }
                        }
                    }
                }
                .padding(.horizontal, 8)
                .padding(.bottom, 110)
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        .background(drawerSurface)
        .overlay(alignment: .bottomLeading) {
            Button {
                agent.newSession()
                close()
            } label: {
                Label("新会话", systemImage: "square.and.pencil")
                    .font(.system(size: 15, weight: .semibold))
                    .foregroundStyle(.white)
                    .padding(.horizontal, 16)
                    .padding(.vertical, 12)
                    .background(Color.blue, in: Capsule())
            }
            .buttonStyle(.plain)
            .padding(.leading, 20)
            .padding(.bottom, 20)
            .accessibilityIdentifier("localNewSession")
        }
        .alert("重命名会话", isPresented: Binding(get: { renaming != nil }, set: { if !$0 { renaming = nil } })) {
            TextField("名称", text: $title)
            Button("保存") {
                if let item = renaming { agent.renameSession(item.id, title: title) }
                renaming = nil
            }
            Button("取消", role: .cancel) { renaming = nil }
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
    @State private var draft: LocalProvider
    @State private var preset: String

    init(agent: LocalAgent, item: LocalProvider) {
        self.agent = agent
        _draft = State(initialValue: item)
        let known = LocalPresets.all.first { $0.baseURL == item.baseURL }?.id
        _preset = State(initialValue: known ?? (item.baseURL.isEmpty ? "" : "custom"))
    }

    private var chosen: LocalPreset? { LocalPresets.named(preset) }

    private func apply(_ id: String) {
        guard let item = LocalPresets.named(id) else { return }
        draft.name = item.name
        draft.baseURL = item.baseURL
        draft.model = item.defaultModel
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
                    Text("选好服务商后通常只需填 API Key。")
                }
                Section {
                    SecureField("API Key", text: $draft.apiKey)
                        .textInputAutocapitalization(.never).autocorrectionDisabled()
                        .accessibilityIdentifier("localAPIKey")
                    if let items = chosen?.models, !items.isEmpty {
                        Picker("模型", selection: $draft.model) {
                            ForEach(items, id: \.self) { item in Text(item).tag(item) }
                        }
                    } else {
                        TextField("模型名称", text: $draft.model)
                            .textInputAutocapitalization(.never).autocorrectionDisabled()
                            .accessibilityIdentifier("localModel")
                    }
                } header: {
                    Text(chosen?.name ?? "连接")
                }
                if chosen == nil {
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
            }
            .navigationTitle(draft.model.isEmpty ? "新的服务商" : "编辑服务商")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("取消") { dismiss() } }
                ToolbarItem(placement: .confirmationAction) {
                    Button("保存") {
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
        }
    }
}

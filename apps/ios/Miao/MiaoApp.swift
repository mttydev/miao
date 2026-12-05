import SwiftUI

@main @MainActor
struct MiaoApp: App {
    @UIApplicationDelegateAdaptor(MiaoApplicationDelegate.self) private var delegate
    @State private var model = AppModel()
    @State private var agent = LocalAgent()
    @AppStorage("miao.language") private var language = ""
    @AppStorage("miao.appearance") private var appearance = ""

    var body: some Scene {
        WindowGroup {
            LocalView(agent: agent, remote: model)
                .onAppear { AppNotifications.shared.bind(model) }
                .environment(\.locale, language.isEmpty ? Locale.autoupdatingCurrent : Locale(identifier: language))
                .preferredColorScheme(appearance == "light" ? .light : appearance == "dark" ? .dark : nil)
        }
    }
}

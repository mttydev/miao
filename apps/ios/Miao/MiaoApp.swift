import SwiftUI
import UIKit

@main @MainActor
struct MiaoApp: App {
    @UIApplicationDelegateAdaptor(MiaoApplicationDelegate.self) private var delegate
    @State private var model = AppModel()
    @State private var agent = LocalAgent()
    @AppStorage("miao.language") private var language = ""
    @AppStorage("miao.appearance") private var appearance = ""
    @AppStorage("miao.fontScale") private var fontScale = 0
    @AppStorage("miao.keepAwake") private var keepAwake = false

    var body: some Scene {
        WindowGroup {
            LocalView(agent: agent, remote: model)
                .onAppear {
                    AppNotifications.shared.bind(model)
                    UIApplication.shared.isIdleTimerDisabled = keepAwake
                }
                .onChange(of: keepAwake) { _, value in
                    UIApplication.shared.isIdleTimerDisabled = value
                }
                .modifier(OptionalFontScaleModifier(scale: fontScale))
                .environment(\.locale, language.isEmpty ? Locale.autoupdatingCurrent : Locale(identifier: language))
                .preferredColorScheme(appearance == "light" ? .light : appearance == "dark" ? .dark : nil)
        }
    }
}

private struct OptionalFontScaleModifier: ViewModifier {
    let scale: Int

    func body(content: Content) -> some View {
        switch scale {
        case -1:
            content.dynamicTypeSize(.small)
        case 1:
            content.dynamicTypeSize(.large)
        case 2:
            content.dynamicTypeSize(.xLarge)
        default:
            content
        }
    }
}

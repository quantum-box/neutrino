import SwiftUI
import UserNotifications

@main
struct MusubiApp: App {
    /// Nothing before the first unlock after a restart. iOS may start the app then, and it must not
    /// take a keychain that is still closed for an empty one.
    @State private var store = Store.ifPossible()
    #if os(iOS)
    @UIApplicationDelegateAdaptor private var push: Push
    #endif
    @AppStorage(Theme.key) private var theme = Theme.people

    init() { UNUserNotificationCenter.current().delegate = Reminders.Taps.shared }

    var body: some Scene {
        #if os(macOS)
        // One window: the open chat and the connection belong to it.
        Window(appName, id: "main") { root }.defaultSize(width: 960, height: 680)
        Window("通話", id: "call") { CallView().frame(minWidth: 420, minHeight: 560) }
            .defaultSize(width: 480, height: 680).defaultLaunchBehavior(.suppressed).restorationBehavior(.disabled)
        #else
        WindowGroup { root }
        #endif
    }

    private var root: some View {
        Group {
            if let store {
                Group {
                    if store.token == nil { AuthView() } else if store.waiting { WaitingView() } else { HomeView() }
                }
                .onOpenURL { url in
                    if let code = Invite.code(in: url.absoluteString) { store.openedInvite = code }
                    // Only a device that is in use can add another one, or a bot.
                    else if store.token != nil, !store.waiting { store.openedCode = OpenedCode(url) }
                }
                .environment(store)
            } else {
                ProgressView().task {
                    while store == nil, !Task.isCancelled {
                        try? await Task.sleep(for: .seconds(1))
                        store = Store.ifPossible()
                    }
                }
            }
        }
        .environment(\.theme, Look(theme))
        .tint(Look(theme).accent)
        .environment(\.locale, Locale(identifier: "ja_JP"))
    }
}

/// The name is still provisional, so it lives only in the project settings.
let appName = Bundle.main.object(forInfoDictionaryKey: "CFBundleDisplayName") as? String ?? ""

#if os(iOS)
import UIKit
@preconcurrency import UserNotifications

/// Notifications that come from outside, while the app is closed.
@MainActor
final class Push: NSObject, UIApplicationDelegate {
    /// Where Apple reaches this device. It may change at any start.
    private static var token: String?
    private static var waiting: [CheckedContinuation<Void, Never>] = []

    /// Tells the server where to ring, once the person allows notifications.
    static func register(_ session: String, while isWanted: () -> Bool) async {
        guard [.authorized, .provisional, .ephemeral].contains(await Reminders.permission()) else { return }
        // An earlier version did not ask for the number on the icon. Nothing is shown for that now.
        _ = try? await UNUserNotificationCenter.current().requestAuthorization(options: [.alert, .sound, .badge])
        #if targetEnvironment(simulator)
        // Nothing can come from Apple here. The server writes what it would send into a file.
        if token == nil {
            let key = "standInToken"
            token = UserDefaults.standard.string(forKey: key) ?? UUID().uuidString.replacingOccurrences(of: "-", with: "").lowercased()
            UserDefaults.standard.set(token, forKey: key)
        }
        #else
        await withCheckedContinuation { done in
            waiting.append(done)
            UIApplication.shared.registerForRemoteNotifications()
        }
        #endif
        // Signed out while this waited.
        guard isWanted(), let token, let key = try? Keychain.noteKey(create: true) else { return }
        var body = ["token": token, "key": key.map { String(format: "%02x", $0) }.joined()]
        body["calls"] = PhoneCalls.shared.token
        let _: Empty? = try? await API.call("PUT", "/v1/push", token: session, body: body)
    }

    func application(_ application: UIApplication, didFinishLaunchingWithOptions options: [UIApplication.LaunchOptionsKey: Any]? = nil) -> Bool {
        PhoneCalls.shared.begin()
        return true
    }

    func application(_ application: UIApplication, didRegisterForRemoteNotificationsWithDeviceToken token: Data) {
        Self.answered(token.map { String(format: "%02x", $0) }.joined())
    }
    /// As in every build without the right to notifications.
    func application(_ application: UIApplication, didFailToRegisterForRemoteNotificationsWithError error: any Error) { Self.answered(nil) }

    private static func answered(_ new: String?) {
        token = new
        let all = waiting
        waiting = []
        all.forEach { $0.resume() }
    }

    /// Read on another device, so there is nothing left to say about it here.
    func application(_ application: UIApplication, didReceiveRemoteNotification info: [AnyHashable: Any]) async -> UIBackgroundFetchResult {
        guard let note = Note.open(info), note.kind == .read else { return .noData }
        await Self.clear { shown, _ in shown.room == note.room && shown.n <= note.n }
        try? await UNUserNotificationCenter.current().setBadgeCount(note.unread)
        return .newData
    }

    private static func clear(_ isOver: (Note, Date) -> Bool) async {
        let center = UNUserNotificationCenter.current()
        let over = await center.deliveredNotifications().filter { shown in Note.open(shown.request.content.userInfo).map { isOver($0, shown.date) } ?? false }
        center.removeDeliveredNotifications(withIdentifiers: over.map(\.request.identifier))
    }

    /// Goes up when nobody is signed in any more, so that whatever began before leaves the icon alone.
    private static var turn = 0

    /// Takes away what was read, or is about a chat without a place here, and puts the right number on the icon.
    /// A chat that is missing from `places` may have begun after they were asked for, at `asOf`.
    static func tidy(_ rooms: [Room], _ places: [String: Int64], left: Set<String>, asOf: Date) async {
        let mine = turn
        var isBehind = false
        await clear { note, date in
            if let place = places[note.room] { return note.n <= place }
            if left.contains(note.room) || date < asOf { return true }
            isBehind = true
            return false
        }
        guard mine == turn, !isBehind else { return }
        try? await UNUserNotificationCenter.current().setBadgeCount(rooms.filter { $0.muted != true }.map(\.unread).reduce(0, +))
    }

    /// Whoever uses this phone next has no business with these.
    static func forget() {
        let center = UNUserNotificationCenter.current()
        center.removeAllDeliveredNotifications()
        turn += 1
        center.setBadgeCount(0)
        Keychain.forgetNoteKey()
        // The server may not have heard of it.
        UIApplication.shared.unregisterForRemoteNotifications()
    }
}
#endif

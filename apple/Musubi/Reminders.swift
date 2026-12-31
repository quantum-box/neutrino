import Observation
@preconcurrency import UserNotifications

/// This device reminds its owner by itself, because the server cannot read any plan.
@MainActor
enum Reminders {
    /// The system keeps no more than 64 per app.
    private static let most = 60
    private static let before: TimeInterval = 3600
    private static var latest: [Item]?
    private static var given: (plans: [Plan], tasks: [UserTask])?
    private static var work: Task<Void, Never>?

    private struct Item: Equatable {
        let id: String, title: String, body: String
        /// The chat it opens. None for a task.
        let room: String
        let at: Date
        /// Until then it stays on screen once it was shown.
        let until: Date
        /// Changes with whatever makes one that was shown untrue.
        let mark: Double
        /// Shown without its title.
        let isHidden: Bool
    }

    /// Asked when the person makes a plan, which is when it makes sense to them.
    static func ask() async {
        _ = try? await UNUserNotificationCenter.current().requestAuthorization(options: [.alert, .sound, .badge])
        again()
    }

    /// The first message is when it makes sense to hear of the answer. The system asks only once.
    static func askOnce() async -> Bool {
        guard await permission() == .notDetermined else { return false }
        await ask()
        return true
    }

    /// The system drops whatever it is given without permission, so this is needed whenever that may have changed.
    static func again() {
        guard let items = latest else { return }
        latest = nil
        set(items)
    }

    static func permission() async -> UNAuthorizationStatus {
        await UNUserNotificationCenter.current().notificationSettings().authorizationStatus
    }

    /// Replaces all reminders with those for these.
    static func set(_ plans: [Plan], _ tasks: [UserTask]) {
        given = (plans, tasks)
        #if os(iOS)
        let isHidden = Shared.settings.bool(forKey: Shared.hidesText)
        #else
        let isHidden = false
        #endif
        set(plans.map { plan in
            Item(id: "plan:\(plan.id)", title: isHidden ? "予定が近づいています" : plan.card.title, body: "\(plan.date.clock) からの予定です。変更がないか、アプリで確認してください。",
                 room: plan.room, at: plan.date.addingTimeInterval(-before), until: plan.date, mark: plan.date.timeIntervalSince1970, isHidden: isHidden)
        } + tasks.compactMap { task in
            task.date.map { Item(id: "task:\(task.id)", title: isHidden ? "用事の時刻です" : task.title, body: isHidden ? "アプリを開いて確かめてください。" : "秘書に頼んだ用事の時刻です。", room: "", at: $0, until: .distantFuture, mark: $0.timeIntervalSince1970, isHidden: isHidden) }
        })
    }

    /// Stickers are there, and the person is elsewhere in the app. `order`: what was asked for, so that a tap opens the right page.
    static func tell(stickersMade isMade: Bool, order: String) {
        let content = UNMutableNotificationContent()
        (content.title, content.body, content.sound) = (isMade ? "スタンプができました" : "スタンプを描けませんでした", isMade ? "押すと見られます。" : "押すと、もう一度試せます。", .default)
        content.userInfo = ["stickers": order]
        Task { try? await UNUserNotificationCenter.current().add(UNNotificationRequest(identifier: "stickers", content: content, trigger: nil)) }
    }

    /// They see them.
    static func forgetStickers() async {
        let center = UNUserNotificationCenter.current()
        let shown = await center.deliveredNotifications().filter { $0.request.content.userInfo["stickers"] != nil }.map(\.request.identifier)
        center.removeDeliveredNotifications(withIdentifiers: shown)
    }

    /// After the choice whether titles may be shown.
    static func renew() { if let given { set(given.plans, given.tasks) } }

    private static func set(_ items: [Item]) {
        guard items != latest else { return }
        latest = items
        let last = work
        // One after another, so that an older list cannot come out on top.
        work = Task {
            await last?.value
            guard latest == items else { return }
            let center = UNUserNotificationCenter.current()
            func isOurs(_ id: String) -> Bool { id.hasPrefix("plan:") || id.hasPrefix("task:") }
            // For anything sooner the time to remind has passed.
            let wanted = items.filter { $0.at > .now }.sorted { $0.at < $1.at }.prefix(most)
            let ids = Set(wanted.map(\.id))
            let old = await center.pendingNotificationRequests().map(\.identifier).filter { isOurs($0) && !ids.contains($0) }
            center.removePendingNotificationRequests(withIdentifiers: old)
            // What was shown already stays, as long as it is still true.
            let now = Dictionary(items.filter { $0.until > .now }.map { ($0.id, $0) }) { a, _ in a }
            let shown = await center.deliveredNotifications().map(\.request)
                .filter { isOurs($0.identifier) && (now[$0.identifier]?.mark != $0.content.userInfo["date"] as? Double || now[$0.identifier]?.isHidden == true && now[$0.identifier]?.title != $0.content.title) }.map(\.identifier)
            center.removeDeliveredNotifications(withIdentifiers: shown)
            for item in wanted {
                let content = UNMutableNotificationContent()
                (content.title, content.body, content.sound) = (item.title, item.body, .default)
                content.userInfo = ["room": item.room, "date": item.mark]
                // Not a calendar date, which would move with the time zone.
                let trigger = UNTimeIntervalNotificationTrigger(timeInterval: max(item.at.timeIntervalSinceNow, 1), repeats: false)
                try? await center.add(UNNotificationRequest(identifier: item.id, content: content, trigger: trigger))
            }
        }
    }

    /// Opens the chat of the reminder that was tapped.
    @MainActor @Observable
    final class Taps: NSObject, UNUserNotificationCenterDelegate {
        static let shared = Taps()
        var opened: String?
        /// The order whose notice was tapped.
        var openedStickers: String?
        /// The chat on screen, which needs no notice.
        var looking: String?

        // Not as `async`: those answer on another thread, and iOS ends the app for that.
        nonisolated func userNotificationCenter(_ center: UNUserNotificationCenter, willPresent notification: UNNotification,
                                                withCompletionHandler answer: @escaping (UNNotificationPresentationOptions) -> Void) {
            // While the app is open it finds out by itself: see StickerMaker and StickerSet.
            if notification.request.content.userInfo["stickers"] != nil, notification.request.trigger is UNPushNotificationTrigger { return answer([]) }
            let room = Note.open(notification.request.content.userInfo)?.room
            let isOnScreen = MainActor.assumeIsolated { room != nil && room == looking }
            answer(isOnScreen ? [] : [.banner, .list, .sound])
        }

        nonisolated func userNotificationCenter(_ center: UNUserNotificationCenter, didReceive response: UNNotificationResponse,
                                                withCompletionHandler done: @escaping () -> Void) {
            let info = response.notification.request.content.userInfo
            let room = info["room"] as? String ?? Note.open(info)?.room
            let stickers = info["stickers"] as? String
            MainActor.assumeIsolated { if let stickers { openedStickers = stickers } else { opened = room } }
            done()
        }
    }
}

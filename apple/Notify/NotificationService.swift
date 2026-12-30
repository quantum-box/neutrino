import UserNotifications

/// Puts the name and the words into a notification. The server and Apple only know that there is
/// something, so this phone opens the message itself. Whenever that fails, the fixed text stays.
final class NotificationService: UNNotificationServiceExtension, @unchecked Sendable {
    private struct Work {
        var content: UNMutableNotificationContent?
        var deliver: ((UNNotificationContent) -> Void)?
        var glance: Glance?
    }
    /// Two threads want it: the one that reads, and the one that hears about the end of the time.
    private let lock = NSLock()
    private var work = Work()

    override func didReceive(_ request: UNNotificationRequest, withContentHandler deliver: @escaping (UNNotificationContent) -> Void) {
        guard let content = request.content.mutableCopy() as? UNMutableNotificationContent else { return deliver(request.content) }
        // Whatever text came along is the server's.
        (content.title, content.subtitle, content.body) = ("", "", "新しいメッセージ")
        guard let note = Note.open(request.content.userInfo), note.kind == .message else { return deliver(content) }
        content.badge = note.unread as NSNumber
        content.threadIdentifier = note.room
        let glance = Shared.settings.bool(forKey: Shared.hidesText) ? nil : Glance()
        lock.withLock { work = Work(content: content, deliver: deliver, glance: glance) }
        guard let glance else { return finish(.nothing) }
        // Not on the thread that hears about the end of the time.
        DispatchQueue.global(qos: .userInitiated).async { [self] in
            let time = DispatchWorkItem { glance.stop() }
            DispatchQueue.global().asyncAfter(deadline: .now() + 20, execute: time)
            let answer = glance.read(note)
            time.cancel()
            finish(answer)
        }
    }

    /// Only once the file is closed again. Suspended in the middle, this would keep the app out of it.
    private func finish(_ answer: Glance.Answer) {
        lock.lock()
        let now = work
        work = Work()
        lock.unlock()
        // The first one to get here delivers.
        guard let content = now.content, let deliver = now.deliver else { return }
        switch answer {
        case .words(let words): (content.title, content.subtitle, content.body) = (words.title, words.subtitle, words.body)
        case .known: (content.sound, content.interruptionLevel) = (nil, .passive)
        case .nothing: break
        }
        deliver(content)
    }

    override func serviceExtensionTimeWillExpire() {
        lock.withLock { work.glance }?.stop()
        finish(.nothing)
    }
}

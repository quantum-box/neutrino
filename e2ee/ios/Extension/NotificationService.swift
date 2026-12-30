import UserNotifications

final class NotificationService: UNNotificationServiceExtension {
    private var deliver: ((UNNotificationContent) -> Void)?
    private var original: UNNotificationContent?

    override func didReceive(_ request: UNNotificationRequest, withContentHandler handler: @escaping (UNNotificationContent) -> Void) {
        deliver = handler
        original = request.content
        let start = ContinuousClock.now
        var outcome = "ok"
        var content = request.content
        do {
            let room = try Core.sync()
            let messages = room.messages
            if let p = room.problem { outcome = p }
            let id = request.content.userInfo["id"] as? String
            // The one this notification is about; the newest if the server did not say.
            if let m = messages.last(where: { $0.id == id }) ?? messages.last,
               let edited = request.content.mutableCopy() as? UNMutableNotificationContent {
                edited.title = m.from
                edited.body = m.text
                content = edited
            }
        } catch {
            outcome = error.localizedDescription
        }
        note("\(outcome)\t\(ContinuousClock.now - start)\t\(memory() / 1024) KB\t\(content.body)")
        handler(content)
    }

    override func serviceExtensionTimeWillExpire() {
        if let original { deliver?(original) }
    }

    private func note(_ line: String) {
        if !FileManager.default.fileExists(atPath: Core.log.path) { FileManager.default.createFile(atPath: Core.log.path, contents: nil) }
        guard let h = try? FileHandle(forWritingTo: Core.log) else { return }
        _ = try? h.seekToEnd()
        try? h.write(contentsOf: Data((line + "\n").utf8))
        try? h.close()
    }

    private func memory() -> UInt64 {
        var info = task_vm_info_data_t()
        var count = mach_msg_type_number_t(MemoryLayout<task_vm_info_data_t>.size / MemoryLayout<natural_t>.size)
        let ok = withUnsafeMutablePointer(to: &info) { p in
            p.withMemoryRebound(to: integer_t.self, capacity: Int(count)) { task_info(mach_task_self_, task_flavor_t(TASK_VM_INFO), $0, &count) }
        }
        return ok == KERN_SUCCESS ? info.phys_footprint : 0
    }
}

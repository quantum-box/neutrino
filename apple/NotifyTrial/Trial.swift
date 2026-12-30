import SwiftUI
import UserNotifications

/// Development only. The Simulator does not start the extension for a notification made with
/// `simctl push`, so this runs its code in a process of its own:
/// SIMCTL_CHILD_PAYLOAD="$(cat payload.json)" xcrun simctl launch --console <device> com.quantumbox.neutrino.trial
@main
struct Trial: App {
    @State private var text = "…"

    var body: some Scene {
        WindowGroup { Text(text).task { text = await run() } }
    }

    private func run() async -> String {
        let environment = ProcessInfo.processInfo.environment
        guard let data = environment["PAYLOAD"]?.data(using: .utf8), let info = try? JSONSerialization.jsonObject(with: data) as? [String: Any] else { return "no payload" }
        let content = UNMutableNotificationContent()
        (content.body, content.sound, content.userInfo) = ("新しいメッセージ", .default, info)
        let service = NotificationService(), start = Date.now, before = memory()
        if let after = environment["EXPIRE"].flatMap(Double.init) {
            DispatchQueue.global().asyncAfter(deadline: .now() + after) { service.serviceExtensionTimeWillExpire() }
        }
        let times = Count()
        service.didReceive(UNNotificationRequest(identifier: "trial", content: content, trigger: nil)) { shown in
            print("TRIAL \(times.next()) [\(shown.title)] [\(shown.subtitle)] [\(shown.body)] badge=\(shown.badge ?? -1) sound=\(shown.sound != nil) ms=\(Int(Date.now.timeIntervalSince(start) * 1000)) MB=\(before)→\(memory())")
        }
        // Long enough to see whether it answers twice.
        try? await Task.sleep(for: .seconds(environment["WAIT"].flatMap(Double.init) ?? 4))
        exit(0)
    }
}

private final class Count: @unchecked Sendable {
    private var n = 0
    private let lock = NSLock()
    func next() -> Int { lock.withLock { n += 1; return n } }
}

private func memory() -> Int {
    var info = task_vm_info_data_t(), count = mach_msg_type_number_t(MemoryLayout<task_vm_info_data_t>.size / MemoryLayout<integer_t>.size)
    let done = withUnsafeMutablePointer(to: &info) { $0.withMemoryRebound(to: integer_t.self, capacity: Int(count)) { task_info(mach_task_self_, task_flavor_t(TASK_VM_INFO), $0, &count) } }
    return done == KERN_SUCCESS ? Int(info.phys_footprint) / 1_048_576 : -1
}

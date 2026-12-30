// The simulator does not start notification extensions for simulated pushes. This runs the
// extension's own code in a separate process instead, on the app's shared file.
// runner <number of notifications>
import UserNotifications

let count = Int(CommandLine.arguments[1])!
for _ in 0..<count {
    let content = UNMutableNotificationContent()
    content.title = "新しいメッセージ"
    content.body = "アプリを開くと読めます"
    let done = DispatchSemaphore(value: 0)
    NotificationService().didReceive(UNNotificationRequest(identifier: "x", content: content, trigger: nil)) {
        print("\($0.title)\t\($0.body)")
        done.signal()
    }
    done.wait()
    Thread.sleep(forTimeInterval: 0.1)
}

import SwiftUI
import UserNotifications

@main
struct TrialApp: App {
    var body: some Scene { WindowGroup { ContentView() } }
}

struct ContentView: View {
    @State private var messages: [Message] = []
    @State private var status = "準備中"
    @State private var rounds = 0

    var body: some View {
        NavigationStack {
            List {
                Section(status) { Text("同期 \(rounds)回・\(messages.count)通") }
                ForEach(messages.reversed()) { m in
                    VStack(alignment: .leading) { Text(m.from).font(.caption); Text(m.text) }
                }
            }
            .navigationTitle("暗号化の試作")
            .toolbar { Button("返事を送る") { act { try Core.send("了解です") } } }
        }
        .task { await run() }
    }

    private func act(_ work: () throws -> Room) {
        do {
            let room = try work()
            (messages, status) = (room.messages, room.problem ?? "正常")
        } catch { status = error.localizedDescription }
    }

    private func run() async {
        _ = try? await UNUserNotificationCenter.current().requestAuthorization(options: [.alert, .sound])
        let env = ProcessInfo.processInfo.environment
        if let server = env["TRIAL_SERVER"] { try? Core.remember(server: server) }
        act { try Core.sync(account: "太郎") }
        // Keeps using the file as hard as it can, so that the extension has to share it.
        while env["TRIAL_BUSY"] != nil, !Task.isCancelled {
            act { try Core.sync() }
            rounds += 1
            try? await Task.sleep(for: .milliseconds(5))
        }
    }
}

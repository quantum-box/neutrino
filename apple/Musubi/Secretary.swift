import SwiftUI

/// The secretary: a chat with nobody else in it. Asking the AI is the only time that anything from
/// here can be read outside my devices.
struct SecretaryView: View {
    @Environment(Store.self) private var store
    @Environment(\.theme) private var theme
    /// Goes to a chat.
    let open: (String) -> Void

    var body: some View {
        NavigationStack {
            if !store.aiAllowed {
                ConsentView { store.aiAllowed = true }.navigationTitle("秘書")
            } else if let desk = store.desk {
                ChatView(room: desk, open: open).id(desk.id)
            } else {
                ProgressView().frame(maxWidth: .infinity, maxHeight: .infinity).navigationTitle(store.online ? "秘書" : "接続中…")
            }
        }
    }
}

/// Before anything goes to the AI for the first time.
struct ConsentView: View {
    @Environment(\.theme) private var theme
    let agree: () -> Void

    var body: some View {
        List {
            Section {
                Text("秘書は、頼んだことに答える AI です。用事を覚えて時刻に知らせたり、返信を下書きしたりします。")
            }
            Section("AI に渡るもの") {
                Label("秘書に書いた文と、残っている用事", systemImage: "text.bubble")
                Label("あなたが選んだときだけ、そのトークの直近\(Store.shownAtMost)件まで", systemImage: "message")
                Label("あなたの名前と、渡したトークで話した人の名前", systemImage: "person")
            }
            Section {
                Text("渡した内容は、このアプリのサーバーと、運営会社の AI 中継サービス（Tachyon）を通って、AI を提供する米国の Anthropic 社に届きます。サーバーと中継サービスには残しません。Anthropic 社には原則30日、規約違反の疑いがあると判定された場合は最長2年残ります。")
                Text("トークの会話を渡すと、そのトークの全員に「AI に渡しました」と表示されます。")
                Text("秘書がほかの人にメッセージを送ることはありません。")
            }
            Section {
                Button("同意して使う", action: agree).frame(maxWidth: .infinity)
            } footer: { Text("この端末での設定です。あとから秘書の画面でやめられます。") }
        }
    }
}

/// What the secretary said, with what came of it.
struct AnswerView: View {
    @Environment(Store.self) private var store
    let answer: Message.Answer
    /// Said again when others came in between.
    let request: String?
    /// The answer that needed a chat has come.
    let isSettled: Bool
    let open: (String) -> Void
    @Environment(\.scenePhase) private var phase
    @State private var picking: Picking?
    @State private var silent = false
    @State private var busy = false
    enum Picking: String, Identifiable { case show, draft; var id: Self { self } }

    private var isOpen: Bool { answer.wantsChat && !isSettled && store.thinking == nil }

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            if let request {
                Text("「\(request)」への返事").lineLimit(1).font(.footnote).foregroundStyle(.secondary).padding(.horizontal, 14)
            }
            if let used = answer.used {
                Text("「\(store.name(ofRoom: used.room))」の会話\(used.count)件を見て答えました").font(.footnote).foregroundStyle(.secondary).padding(.horizontal, 14)
            }
            Text(answer.text).textSelection(.enabled)
                .padding(.horizontal, 14).padding(.vertical, 8)
                .background(Color.received, in: .rect(cornerRadius: 18))
                .accessibilityLabel("秘書、\(answer.text)")
            if isOpen {
                Button("見せるトークを選ぶ") { picking = .show }.buttonStyle(.bordered)
            }
            ForEach(answer.tasks) { task in
                line(task, note: task.state == .done ? "（完了）" : "", icon: task.state == .proposed ? "circle.dashed" : "checklist")
                if task.state == .proposed { button("用事に追加", task) }
            }
            if silent, answer.tasks.contains(where: { $0.state == .open && $0.date ?? .distantPast > .now }) {
                Text("お知らせがオフのため、時刻になっても知らせません。OS の設定の「通知」でオンにできます。").font(.footnote).foregroundStyle(.secondary).padding(.horizontal, 14)
            }
            ForEach(answer.done) { task in
                line(task, note: task.state == .done ? "（完了）" : "（完了を取り消しました）", icon: task.state == .done ? "checkmark.circle" : "circle")
                if task.state == .done { button("完了を取り消す", task) }
            }
            if let draft = answer.draft { card(draft) }
        }
        .task(id: [phase == .active ? 1 : 0, store.thinking == nil ? 1 : 0, store.remindersAsked]) { silent = await Reminders.permission() == .denied }
        // Makes way for an invite opened from outside the app.
        .onChange(of: store.openedInvite) { _, code in if code != nil { picking = nil } }
        .onChange(of: store.openedCode) { _, code in if code != nil { picking = nil } }
        .sheet(item: $picking) { what in
            Group {
                switch what {
                case .show:
                    RoomPicker(title: "見せるトーク", note: "選んだトークの直近\(Store.shownAtMost)件までを AI に渡します。渡したことは、そのトークの全員に表示されます。") { room in
                        Task { await store.answer(answer.to, showing: room) }
                    }
                case .draft:
                    RoomPicker(title: "下書きを入れるトーク", note: "入力欄に入ります。まだ送信されません。") { use(answer.draft ?? "", in: $0.id) }
                }
            }
            .modifier(IntruderWarning())
        }
    }

    private func line(_ task: Message.Answer.New, note: String, icon: String) -> some View {
        Label {
            Text(task.title + note) + Text(task.date.map { "　\($0.day) \($0.clock)" } ?? "").foregroundStyle(.secondary)
        } icon: { Image(systemName: icon) }
            .font(.subheadline).padding(.horizontal, 14)
    }

    private func button(_ title: String, _ task: Message.Answer.New) -> some View {
        Button(title) {
            busy = true
            Task {
                let worked = await store.finish(task.id, false)
                busy = false
                if worked, task.date ?? .distantPast > .now {
                    await Reminders.ask()
                    silent = await Reminders.permission() == .denied
                }
            }
        }
        .buttonStyle(.bordered).disabled(busy).padding(.horizontal, 14)
        .accessibilityLabel(task.state == .done ? "「\(task.title)」の\(title)" : "「\(task.title)」を\(title)")
    }

    private func use(_ draft: String, in room: String) {
        let old = store.drafts[room] ?? ""
        store.drafts[room] = old.isEmpty ? draft : old + "\n" + draft
        open(room)
    }

    /// It only fills in the text field; the person sends it.
    private func card(_ draft: String) -> some View {
        // Its chat may be gone by now, or closed. And it may be meant for somebody else.
        let target = answer.used.flatMap { store.room($0.room) }.flatMap { store.stop(in: $0) == nil ? $0 : nil }
        return VStack(alignment: .leading, spacing: 10) {
            Text("下書き").font(.footnote).foregroundStyle(.secondary)
            Text(draft).textSelection(.enabled)
            Divider()
            if let target {
                Button { use(draft, in: target.id) } label: {
                    Text("「\(target.name(for: store.me?.id ?? ""))」の入力欄に入れる").frame(maxWidth: .infinity, minHeight: 44).contentShape(.rect)
                }
                .buttonStyle(.borderless).padding(.vertical, -8)
                Divider()
            }
            Button { picking = .draft } label: {
                Text(target == nil ? "トークを選んで入力欄に入れる" : "ほかのトークを選ぶ").frame(maxWidth: .infinity, minHeight: 44).contentShape(.rect)
            }
            .buttonStyle(.borderless).padding(.vertical, -8)
        }
        .padding(14)
        .frame(maxWidth: 320, alignment: .leading)
        .overlay { RoundedRectangle(cornerRadius: 18).stroke(.quaternary) }
    }
}

private struct RoomPicker: View {
    @Environment(Store.self) private var store
    @Environment(\.dismiss) private var dismiss
    let title: String, note: String
    let pick: (Room) -> Void

    var body: some View {
        let rooms = store.rooms.filter { !$0.isSecretary && store.stop(in: $0) == nil }
        NavigationStack {
            List {
                Section {
                    ForEach(rooms) { room in
                        Button(room.name(for: store.me?.id ?? "")) { dismiss(); pick(room) }.foregroundStyle(.primary)
                    }
                } footer: { Text(rooms.isEmpty ? "選べるトークがありません。" : note) }
            }
            .navigationTitle(title)
            .inlineTitle()
            .toolbar { ToolbarItem(placement: .cancellationAction) { Button("キャンセル") { dismiss() } } }
        }
        .presentationDetents([.medium, .large])
        .frame(minWidth: 320, minHeight: 300)
    }
}

/// Ideas for a reply, or a summary, of the chat it is opened from.
struct AssistSheet: View {
    enum What: Hashable { case replies, summary }
    @Environment(Store.self) private var store
    @Environment(\.dismiss) private var dismiss
    let what: What
    let room: Room
    /// Puts a reply into the text field.
    let use: (String) -> Void
    @State private var items: [String]?
    @State private var problem: String?
    @State private var attempt = 0

    var body: some View {
        NavigationStack {
            Group {
                if !store.aiAllowed { ConsentView { store.aiAllowed = true } } else { result }
            }
            .navigationTitle(what == .replies ? "返信の案" : "会話の要約")
            .inlineTitle()
            .toolbar { ToolbarItem(placement: .cancellationAction) { Button("閉じる") { dismiss() } } }
        }
        .presentationDetents([.medium, .large])
        .frame(minWidth: 320, minHeight: 300)
    }

    private var result: some View {
        List {
            if let items {
                Section {
                    ForEach(items, id: \.self) { item in
                        if what == .replies {
                            Button(item) { use(item); dismiss() }.foregroundStyle(.primary)
                        } else {
                            Text(item).textSelection(.enabled)
                        }
                    }
                } footer: { Text(what == .replies ? "選ぶと入力欄に入ります。まだ送信されません。" : "直近\(Store.shownAtMost)件までの要約です。AI は間違えることがあります。") }
            } else if let problem {
                Section { Text(problem); Button("もう一度試す") { attempt += 1 } }
            } else {
                HStack(spacing: 12) { ProgressView(); Text("考えています…").foregroundStyle(.secondary) }
            }
        }
        .task(id: attempt) {
            problem = nil
            do { items = try await store.assist(what, in: room) } catch is CancellationError {} catch { problem = error.localizedDescription }
        }
    }
}

struct TaskRow: View {
    @Environment(Store.self) private var store
    let task: UserTask
    /// Ticked off just now. It stays in sight for a while, in case that was a mistake.
    let isDone: Bool
    let change: (Bool) async -> Void
    @State private var busy = false

    var body: some View {
        HStack(spacing: 8) {
            Button {
                busy = true
                Task {
                    await change(!isDone)
                    busy = false
                }
            } label: {
                Image(systemName: isDone ? "checkmark.circle.fill" : "circle").font(.title2)
                    .dynamicTypeSize(...DynamicTypeSize.xxxLarge).frame(width: 36, height: 44)
            }
            .buttonStyle(.borderless)
            .disabled(busy)
            .accessibilityLabel(isDone ? "「\(task.title)」の完了を取り消す" : "「\(task.title)」を完了にする")
            VStack(alignment: .leading, spacing: 2) {
                Text(task.title).foregroundStyle(isDone ? .secondary : .primary)
                if isDone {
                    Text("完了。丸をもう一度押すと戻せます").font(.subheadline).foregroundStyle(.secondary)
                } else if let date = task.date {
                    let late = date < .now
                    Text("\(date.day) \(date.clock)\(late ? "・時刻を過ぎています" : "")")
                        .font(.subheadline).foregroundStyle(late ? AnyShapeStyle(.red) : AnyShapeStyle(.secondary))
                }
            }
        }
    }
}

import SwiftUI

struct NewGroupView: View {
    @Environment(Store.self) private var store
    @Environment(\.dismiss) private var dismiss
    @State private var title = ""
    @State private var picked: Set<String> = []
    @State private var problem: String?
    @State private var busy = false
    /// The same for every try, so that there is only one group.
    @State private var id = UUID().uuidString.replacingOccurrences(of: "-", with: "").lowercased()
    let open: (String) -> Void

    var body: some View {
        NavigationStack {
            Form {
                Section { TextField("グループの名前", text: $title) } footer: { Problem(text: problem) }
                Section { FriendPicker(friends: store.friends.filter { !$0.isBot }, picked: $picked) } header: { Text("メンバー") } footer: {
                    // A grey button alone does not say what it waits for.
                    if title.isBlank || picked.isEmpty {
                        Text(!title.isBlank ? "メンバーを選ぶと、作成できます。" : picked.isEmpty ? "グループの名前とメンバーを決めると、作成できます。" : "グループの名前を決めると、作成できます。")
                    }
                }
            }
            .formStyle(.grouped)
            .navigationTitle("グループを作成")
            .inlineTitle()
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("閉じる") { dismiss() } }
                ToolbarItem(placement: .confirmationAction) {
                    if busy { ProgressView() } else { Button("作成", action: create).disabled(title.isBlank || picked.isEmpty) }
                }
            }
        }
        .frame(minWidth: 320, minHeight: 360)
    }

    private func create() {
        (busy, problem) = (true, nil)
        Task {
            defer { busy = false }
            do {
                try await store.createGroup(id, title: title.trimmingCharacters(in: .whitespacesAndNewlines), members: Array(picked))
                open(id)
                dismiss()
            } catch { problem = error.localizedDescription }
        }
    }
}

struct FriendPicker: View {
    let friends: [User]
    @Binding var picked: Set<String>

    var body: some View {
        ForEach(friends) { friend in
            Toggle(isOn: .init(
                get: { picked.contains(friend.id) },
                set: { if $0 { picked.insert(friend.id) } else { picked.remove(friend.id) } })) {
                HStack(spacing: 12) {
                    Avatar(name: friend.name, id: friend.id)
                    Text(friend.name)
                }
            }
        }
    }
}

/// Shows us what someone wrote. Only the messages that are ticked leave this device.
struct ReportView: View {
    @Environment(Store.self) private var store
    @Environment(\.dismiss) private var dismiss
    let room: Room
    @State private var about = ""
    @State private var reason = "spam"
    @State private var picked: Set<String> = []
    @State private var unfriend = true
    @State private var problem: String?
    @State private var busy = false
    @State private var done = false

    /// Also those who have left since.
    private var others: [User] {
        let gone = Set((store.messages[room.id] ?? []).filter(\.isSaid).map(\.senderId)).subtracting(room.members.map(\.id))
        return (room.members + gone.sorted().map { store.user($0) }).filter { $0.id != store.me?.id }
    }
    private var person: User? { others.first { $0.id == about } ?? others.first }
    private var said: [Message] { (store.messages[room.id] ?? []).filter { $0.isSaid && $0.senderId == person?.id && $0.card?.toldBy == nil }.suffix(20) }
    private var isFriend: Bool { store.friends.contains { $0.id == person?.id } }

    var body: some View {
        NavigationStack {
            Form {
                if others.count > 1 {
                    Picker("だれを", selection: $about) { ForEach(others) { Text($0.name).tag($0.id) } }
                }
                Picker("理由", selection: $reason) {
                    Text("迷惑な宣伝").tag("spam")
                    Text("いやがらせ").tag("abuse")
                    Text("詐欺").tag("fraud")
                    Text("その他").tag("other")
                }
                Section {
                    ForEach(said) { message in
                        Toggle(isOn: .init(get: { picked.contains(message.id) }, set: { if $0 { picked.insert(message.id) } else { picked.remove(message.id) } })) {
                            VStack(alignment: .leading) {
                                Text(message.words).lineLimit(3)
                                Text("\(message.date.day) \(message.date.clock)").font(.footnote).foregroundStyle(.secondary)
                            }
                        }
                    }
                } header: { Text("運営に見せるメッセージ") } footer: {
                    Text("会話は暗号化されていて、運営には読めません。選んだメッセージだけを、この端末から運営に送ります。相手には知らせません。")
                }
                if isFriend { Section { Toggle("友だちからも外す", isOn: $unfriend) } }
                Problem(text: problem)
            }
            .formStyle(.grouped)
            .navigationTitle("通報")
            .inlineTitle()
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("キャンセル") { dismiss() } }
                ToolbarItem(placement: .confirmationAction) {
                    if busy { ProgressView() } else { Button("送信", action: send).disabled(person == nil) }
                }
            }
        }
        .frame(minWidth: 340, minHeight: 420)
        .onAppear { about = others.first?.id ?? "" }
        .onChange(of: about) { picked = [] }
        .alert("通報を受け付けました", isPresented: $done) { Button("OK") { dismiss() } }
    }

    private func send() {
        guard let person else { return }
        (busy, problem) = (true, nil)
        Task {
            defer { busy = false }
            do {
                try await store.report(person, in: room, reason: reason, messages: said.filter { picked.contains($0.id) })
                if isFriend, unfriend { try await store.remove(person) }
                done = true
            } catch { problem = error.localizedDescription }
        }
    }
}

struct AccountView: View {
    @Environment(Store.self) private var store
    @Environment(\.dismiss) private var dismiss
    @AppStorage(Theme.key) private var theme = Theme.people
    @State private var removing: User?
    @State private var problem: String?

    private var watch: String {
        let who = Set(store.ledgerFaults.map(\.account)).sorted().map { $0 == store.me?.id ? "あなた" : store.user($0).name }
        if !who.isEmpty { return "食い違いがあります（\(who.joined(separator: "、"))）" }
        guard let ledger = store.ledger, ledger.at > 0 else { return "まだ確かめていません" }
        let at = Date(timeIntervalSince1970: Double(ledger.at) / 1000)
        return "問題なし（\(at.day) \(at.clock)）"
    }

    var body: some View {
        NavigationStack {
            Form {
                Section {
                    LabeledContent("名前", value: store.me?.name ?? "")
                    LabeledContent("ID", value: "@\(store.me?.handle ?? "")").textSelection(.enabled)
                    if let number = store.mine?.number {
                        LabeledContent("確認番号") { Text(number).monospacedDigit() }.textSelection(.enabled)
                    }
                } footer: {
                    if store.mine != nil { Text("友だちに「確認番号」を聞かれたときは、この番号を電話で伝えると、本人だと確かめてもらえます。") }
                }
                Section {
                    LabeledContent("鍵の見張り", value: watch)
                } footer: {
                    Text("あなたと友だちの鍵がすり替えられていないか、サーバーの公開の記録で自動で確かめています。")
                }
                Section {
                    NavigationLink { DevicesView() } label: {
                        Label("スマホを替える・なくした", systemImage: "iphone.gen3")
                    }
                    NavigationLink { LoginsView() } label: { Label("ログイン方法", systemImage: "key") }
                    NavigationLink { BotsView() } label: { Label("ボット", systemImage: "terminal") }
                }
                Section {
                    Picker("テーマ", selection: $theme) {
                        ForEach(Theme.allCases) { choice in
                            HStack {
                                Text(choice.name)
                                Spacer()
                                ThemeSample(theme: choice)
                            }
                        }
                    }
                    .pickerStyle(.inline).labelsHidden()
                } header: { Text("テーマ") } footer: { Text("この端末での設定です。") }
                if store.stickerAiAllowed {
                    Section {
                        Toggle("AI でスタンプを作る", isOn: .init(get: { store.stickerAiAllowed }, set: { store.stickerAiAllowed = $0 }))
                    } footer: { Text("この端末での設定です。") }
                }
                #if os(iOS)
                NoticeSettings()
                #endif
                if store.friends.contains(where: { !$0.isBot }) {
                    Section {
                        ForEach(store.friends.filter { !$0.isBot }) { friend in
                            LabeledContent(friend.name) {
                                Button("外す", role: .destructive) { removing = friend }.buttonStyle(.borderless)
                            }
                        }
                        Problem(text: problem)
                    } header: { Text("友だち") }
                }
                Section { SignOutButton() }
                Section { NavigationLink("アカウントの削除") { DeleteAccountView() } }
                Section { NavigationLink("ライセンス") { LicensesView() } }
            }
            .formStyle(.grouped)
            .themedForm(Look(theme))
            .navigationTitle("アカウント")
            .inlineTitle()
            .toolbar { ToolbarItem(placement: .confirmationAction) { Button("完了") { dismiss() } } }
            .confirmationDialog("\(removing?.name ?? "")さんを友だちから外しますか？", isPresented: .init(
                get: { removing != nil }, set: { if !$0 { removing = nil } }), titleVisibility: .visible, presenting: removing) { friend in
                Button("外す", role: .destructive) {
                    problem = nil
                    Task { do { try await store.remove(friend) } catch { problem = error.localizedDescription } }
                }
            } message: { _ in Text("お互いにメッセージを送れなくなります。これまでの会話は残ります。") }
        }
        .frame(minWidth: 340, minHeight: 420)
        .sheet(isPresented: .init(get: { store.codeToKeep != nil }, set: { _ in })) { KeepCodeView().modifier(IntruderWarning()) }
        .onAppear { store.accountIsOpen = true }
        .onDisappear { store.accountIsOpen = false }
    }
}

#if os(iOS)
private struct NoticeSettings: View {
    @Environment(\.openURL) private var openURL
    @Environment(\.scenePhase) private var phase
    @AppStorage(Shared.hidesText, store: Shared.settings) private var hidesText = false
    @State private var isOff = false

    var body: some View {
        Section {
            if isOff {
                Button("iPhone の設定で通知をオンにする") {
                    if let url = URL(string: UIApplication.openNotificationSettingsURLString) { openURL(url) }
                }
            }
            Toggle("名前と本文を表示", isOn: .init(get: { !hidesText }, set: { hidesText = !$0 })).disabled(isOff)
        } header: { Text("通知") } footer: {
            Text(isOff ? "通知がオフのため、アプリを閉じている間は知らせが届きません。" : "オフにすると「新しいメッセージ」とだけ表示し、予定や用事の題名も出しません。本文はこの端末の中で開くので、運営や Apple には読めません。")
        }
        // It may have been changed in the settings meanwhile.
        .task(id: phase) { if phase == .active { isOff = await Reminders.permission() == .denied } }
        .onChange(of: hidesText) { Reminders.renew() }
    }
}

/// For this chat, on all my devices.
struct MuteButton: View {
    @Environment(Store.self) private var store
    let room: Room

    var body: some View {
        let isMuted = store.room(room.id)?.muted == true
        Button(isMuted ? "通知をオンにする" : "通知をオフにする", systemImage: isMuted ? "bell" : "bell.slash") {
            Task { do { try await store.mute(room.id, !isMuted) } catch { store.error = error.localizedDescription } }
        }
    }
}
#endif

extension View {
    func inlineTitle() -> some View {
        #if os(iOS)
        navigationBarTitleDisplayMode(.inline)
        #else
        self
        #endif
    }
}

extension String {
    var isBlank: Bool { trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }
}

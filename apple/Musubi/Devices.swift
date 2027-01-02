import AuthenticationServices
import PhotosUI
import SwiftUI
#if os(iOS)
import VisionKit
#endif

/// Signed in, but this device is not on the owner's list yet.
struct WaitingView: View {
    @Environment(Store.self) private var store
    @Environment(\.scenePhase) private var phase
    @State private var typing = false
    @State private var startingOver = false
    @State private var leaving = false
    @State private var stopping = false
    @State private var busy = false
    @State private var problem: String?
    @State private var now = Date.now

    private var restart: MyKeys.Restart? { store.keys?.restart.flatMap { $0.device == store.thisDevice ? $0 : nil } }

    var body: some View {
        NavigationStack {
            Form {
                if let me = store.me {
                    Section("ログインするアカウント") { LabeledContent(me.name, value: "@\(me.handle)") }
                }
                MyDoubtNotice()
                if store.hasCode, let me = store.me {
                    Section {
                        Button {
                            run {
                                guard await confirmOwner("\(me.name)さんの会話を、この端末に戻します") else { return }
                                try await store.recoverWithSavedCode()
                            }
                        } label: { if busy { ProgressView() } else { Text("\(me.name)さん（@\(me.handle)）の会話を、この端末に戻す") } }
                    } header: { Text("この端末に復元コードがあります") } footer: {
                        Text("家族で同じ Apple Account を使っているときは、自分の名前か確かめてください。")
                    }
                }
                if let restart {
                    Section {
                        if restart.ready <= now {
                            Button("はじめ直す") { run { try await store.finishStartingOver() } }
                        } else {
                            LabeledContent("使えるようになる時刻", value: "\(restart.ready.day) \(restart.ready.clock)")
                        }
                        Button("やめる", role: .destructive) { stopping = true }
                            .confirmationDialog("はじめ直しをやめますか？", isPresented: $stopping, titleVisibility: .visible) {
                                Button("はじめ直しをやめる", role: .destructive) { run { try await store.stopStartingOver() } }
                            } message: { Text("もう一度はじめるときは、また1日待ちます。") }
                    } header: { Text("はじめ直しの受付中") } footer: {
                        Text("乗っ取りを防ぐため、1日待ちます。その間に前の端末でアプリを開くと、知らせが出ます。前の端末から止められると、はじめ直せません。")
                    }
                }
                Section {
                    if let key = store.thisDevice, let image = QRCode.image(DeviceCode.text(key)) {
                        VStack(spacing: 12) {
                            Image(decorative: image, scale: 1).interpolation(.none).resizable().scaledToFit()
                                .accessibilityHidden(false).accessibilityLabel("この端末の QR コード")
                                .frame(width: 180, height: 180).padding(16).background(.white, in: .rect(cornerRadius: 16))
                            CopyText(text: DeviceCode.text(key), label: "端末のコードをコピー")
                        }
                        .frame(maxWidth: .infinity).padding(.vertical, 8)
                    }
                } header: { Text("前の端末がある") } footer: {
                    Text("前の端末でアカウントの画面から「スマホを替える・なくした」→「新しい端末を追加」を開き、この QR コードを読み取ってください。前の端末のカメラアプリで読み取っても開きます。")
                }
                Section {
                    Button("復元コードを入力") { typing = true }
                } header: { Text("前の端末がない") } footer: {
                    Text("同じ Apple Account の iPhone・iPad・Mac で iCloud キーチェーンを使っていれば、しばらく待つと、上に「この端末に戻す」と出ます。")
                }
                if restart == nil {
                    Section { Button("どちらもない") { startingOver = true } }
                }
                if let problem { Section { Problem(text: problem) } }
                Section {
                    Button("ログインをやめる", role: .destructive) { leaving = true }
                        .confirmationDialog("ログインをやめますか？", isPresented: $leaving, titleVisibility: .visible) {
                            Button("ログインをやめる", role: .destructive) { run { try await store.signOut() } }
                        } message: { Text("はじめ直しの受付も取り消します。この端末にあるトークと、まだ送れていないメッセージは消えません。") }
                }
            }
            .formStyle(.grouped)
            .navigationTitle("新しい端末でログイン")
            .inlineTitle()
            .sheet(isPresented: $typing) { TypeCodeView(title: "復元コード") { try await store.recover(with: $0) } }
            .confirmationDialog("はじめ直しますか？", isPresented: $startingOver, titleVisibility: .visible) {
                Button("はじめ直す", role: .destructive) { run { try await store.startOver() } }
            } message: { Text("名前と ID は同じですが、新しいアカウントになります。これまでのトークと用事は見られません。ボットは止まるので、もう一度追加してください。友だちには新しい申請が届くので、電話などで本人だと伝えて、承認してもらってください。使えるのは1日後からです。") }
        }
        .task(id: phase) {
            while phase == .active || phase == .inactive, !Task.isCancelled {
                now = .now
                await store.checkWaiting()
                try? await Task.sleep(for: .seconds(3))
            }
        }
    }

    private func run(_ work: @escaping () async throws -> Void) {
        guard !busy else { return }
        (busy, problem) = (true, nil)
        Task {
            defer { busy = false }
            do { try await work() } catch is CancellationError {} catch { problem = error.localizedDescription }
        }
    }
}

/// After coming back with the code: is the old phone still here, or did somebody take it?
struct OldDevicesView: View {
    @Environment(Store.self) private var store
    @State private var removing: MyKeys.Device?
    @State private var problem: String?
    @State private var busy = false

    var body: some View {
        NavigationStack {
            Form {
                Section {
                    ForEach(store.oldDevices) { device in
                        LabeledContent {
                            Button("ない", role: .destructive) { removing = device }.buttonStyle(.bordered).disabled(busy)
                                .accessibilityLabel("\(device.name)は手元にない")
                        } label: {
                            Text(device.name)
                            Text("最後に使った日：\(device.seen.day)")
                        }
                    }
                } footer: { Text("「ない」を押すと、その端末からは新しいメッセージを見られなくなります。復元コードも新しくなります。") }
                if let problem { Section { Problem(text: problem) } }
                Section { Button(store.oldDevices.count == 1 ? "手元にある" : "残りは手元にある") { store.oldDevicesAreHere() }.disabled(busy) }
            }
            .formStyle(.grouped)
            .navigationTitle("前の端末は、手元にありますか？")
            .inlineTitle()
            .confirmationDialog("\(removing?.name ?? "")を外しますか？", isPresented: .init(
                get: { removing != nil }, set: { if !$0 { removing = nil } }), titleVisibility: .visible, presenting: removing) { device in
                Button("外す", role: .destructive) { remove(device) }
            } message: { Text(store.beforeRemoving + "最後に使った日は \($0.seen.day) です。外した端末は、もう一度追加するまで使えません。復元コードも新しくなるので、書き留め直してください。") }
        }
        .interactiveDismissDisabled()
        .frame(minWidth: 340, minHeight: 360)
    }

    private func remove(_ device: MyKeys.Device) {
        (busy, problem) = (true, nil)
        Task {
            defer { busy = false }
            guard await confirmOwner("端末を外します") else { return }
            do {
                _ = try await store.remove(devices: [device.key])
                if store.oldDevices.isEmpty { store.oldDevicesAreHere() }
            } catch { problem = error.localizedDescription }
        }
    }
}

/// The account is about to be deleted. Seen on all my devices, any of which can stop it.
struct LeavingNotice: View {
    @Environment(Store.self) private var store
    @State private var problem: String?

    var body: some View {
        if let date = store.keys?.leaves {
            Section {
                VStack(alignment: .leading, spacing: 8) {
                    Label("このアカウントは、\(date.day) \(date.clock)に削除されます", systemImage: "trash").font(.headline)
                    Text("覚えがないときや、気が変わったときは、取り消してください。").font(.callout)
                    Button("削除を取り消す") {
                        problem = nil
                        Task { do { try await store.stay() } catch { problem = error.localizedDescription } }
                    }
                    .buttonStyle(.bordered)
                    Problem(text: problem)
                }
                .padding(.vertical, 4)
            }
        }
    }
}

/// When the server's public record of everybody's keys is not as it should be.
struct LedgerNotice: View {
    @Environment(Store.self) private var store

    var body: some View {
        let new = store.ledgerFaults.filter { !$0.read }
        let own = new.filter { $0.kind == .own }, split = new.filter { $0.kind == .split }, swap = new.filter { $0.kind == .swap }
        let gone = store.ledgerFaultsOfTheGone.filter { !$0.read }
        if !own.isEmpty {
            notice("あなたの名前で、別の鍵が登録されました", "だれかがあなたになりすまし、友だちのメッセージを読んでいるおそれがあります。電話など、このアプリ以外の方法で友だちに知らせてください。", own)
        }
        if !split.isEmpty {
            notice("サーバーの記録が食い違っています", "人によって違う鍵を見せているおそれがあります。原因がわかるまで、大事な話は、会って QR コードで確かめた人とだけにしてください。", split)
        }
        if !swap.isEmpty {
            notice("\(names(swap.map(\.account)))の鍵が、途中で入れ替えられました", "前の鍵か新しい鍵のどちらかが偽物です。これまでのメッセージを、だれかに読まれたおそれがあります。会って QR コードを読み取り、本人の鍵か確かめてください。", swap)
        }
        if !gone.isEmpty {
            notice("\(names(gone.map(\.account)))の鍵が、公開の記録と違います", "この端末が使っていた鍵は、偽物のおそれがあります。これまでのメッセージを、だれかに読まれたかもしれません。電話など、このアプリ以外の方法で本人に知らせてください。", gone)
        }
        if let late = store.ledger?.late, !late.isEmpty {
            notice("\(names(late))の鍵を確かめられません", "サーバーの公開の記録で確かめられるまで、メッセージを送らずに待ちます。会って QR コードを読み取れば、すぐに送れます。" + (store.isLedgerLate ? "端末の日付と時刻がずれていると確かめられないので、合っているか見てください。" : ""), [])
        } else if own.isEmpty, split.isEmpty, swap.isEmpty, gone.isEmpty, store.isLedgerLate {
            notice("友だちの鍵を、しばらく確かめられていません", "通信できる場所でアプリを開いても消えないときは、端末の日付と時刻を確かめてください。合っていれば、サーバーが答えていません。", [])
        }
    }

    private func names(_ ids: [String]) -> String {
        let all = Set(ids).sorted().map { store.knownName($0) + "さん" }
        return all.prefix(3).joined(separator: "、") + (all.count > 3 ? "ほか\(all.count - 3)人" : "")
    }

    private func notice(_ title: String, _ text: String, _ faults: [Talk.Ledger.Fault]) -> some View {
        Section {
            VStack(alignment: .leading, spacing: 8) {
                Label(title, systemImage: "exclamationmark.shield").font(.headline)
                Text(text).font(.callout)
                if !faults.isEmpty { Button("確認しました") { Task { await store.readLedger(faults) } }.buttonStyle(.bordered) }
            }
            .padding(.vertical, 4)
        }
    }
}

/// My conversations as kept for all my devices, when something is the matter with them.
struct HistoryNotice: View {
    @Environment(Store.self) private var store
    @State private var asking = false
    @State private var typing = false
    @State private var problem: String?

    private var alone: Bool { (store.mine?.active.count ?? 1) <= 1 }

    var body: some View {
        if store.history == .waiting {
            Section {
                VStack(alignment: .leading, spacing: 8) {
                    Label("前の会話を待っています", systemImage: "arrow.down.circle").font(.headline)
                    Text(alone ? "使っている端末はこれだけなので、復元コードで受け取ってください。" : "ほかの端末でこのアプリを開くと、これまでの会話が届きます。その端末が手元になければ、復元コードでも受け取れます。").font(.callout)
                    Button("復元コードで受け取る") { typing = true }.buttonStyle(.bordered)
                    if alone { Button("あきらめて、控えを作り直す", role: .destructive) { asking = true }.buttonStyle(.borderless) }
                    Problem(text: problem)
                }
                .padding(.vertical, 4)
            }
            .sheet(isPresented: $typing) { TypeCodeView(title: "復元コード") { try await store.bringHistory(with: $0) } }
            .modifier(BeginAnew(asking: $asking, problem: $problem))
        } else if store.history == .wrong {
            Section {
                VStack(alignment: .leading, spacing: 8) {
                    Label("会話の控えを確かめられません", systemImage: "exclamationmark.shield").font(.headline)
                    Text("サーバーに預けた会話が、前と食い違っています。この端末の会話は無事です。続くようなら、この端末の会話で控えを作り直せます。").font(.callout)
                    Button("控えを作り直す") { asking = true }.buttonStyle(.bordered)
                    Problem(text: problem)
                }
                .padding(.vertical, 4)
            }
            .modifier(BeginAnew(asking: $asking, problem: $problem))
        }
    }

    private struct BeginAnew: ViewModifier {
        @Environment(Store.self) private var store
        @Binding var asking: Bool
        @Binding var problem: String?

        func body(content: Content) -> some View {
            content.confirmationDialog("控えを作り直しますか？", isPresented: $asking, titleVisibility: .visible) {
                Button("作り直す", role: .destructive) {
                    problem = nil
                    Task { do { try await store.beginHistoryAnew() } catch { problem = error.localizedDescription } }
                }
            } message: { Text("前の控えにだけ残っている会話は、失われます。") }
        }
    }
}

/// My devices, the recovery code, and what to do when a phone is replaced or lost.
struct DevicesView: View {
    @Environment(Store.self) private var store
    @State private var removing: Leaving?
    @State private var problem: String?
    @State private var busy = false

    private struct Leaving { let key: String, name: String }

    var body: some View {
        Form {
            MyDoubtNotice()
            RestartNotice()
            HistoryNotice()
            Section {
                // The signed list decides who is here. The server only adds names and dates.
                ForEach(store.mine?.active ?? [], id: \.self) { key in
                    let device = store.keys?.devices.first { $0.key == key }
                    LabeledContent {
                        if key != store.thisDevice {
                            Button("外す", role: .destructive) { removing = Leaving(key: key, name: device?.name ?? "不明な端末") }
                                .buttonStyle(.borderless).disabled(busy)
                        }
                    } label: {
                        Text(device?.name ?? "不明な端末")
                        Text(key == store.thisDevice ? "この端末" : device.map { "追加：\($0.added.day)\n最後に使った日：\($0.seen.day)" } ?? "覚えがなければ外してください")
                    }
                }
            } header: { Text("使っている端末") } footer: {
                Text("なくしたときは、次の順に進めてください。\n1. 「設定」アプリの Apple Account から、その端末を外す\n2. 携帯電話会社に連絡して、SIM を止める\n3. ここで「外す」を押す")
            }
            Section {
                NavigationLink { AddDeviceView() } label: { Label("新しい端末を追加", systemImage: "plus") }
                NavigationLink { RecoveryCodeView() } label: { Label("復元コード", systemImage: "doc.text") }
            }
            if let problem { Section { Problem(text: problem) } }
        }
        .formStyle(.grouped)
        .navigationTitle("スマホを替える・なくした")
        .inlineTitle()
        .task { await load() }
        .confirmationDialog("\(removing?.name ?? "")を外しますか？", isPresented: .init(
            get: { removing != nil }, set: { if !$0 { removing = nil } }), titleVisibility: .visible, presenting: removing) { device in
            Button("外す", role: .destructive) { remove(device) }
        } message: { _ in Text(store.beforeRemoving + "外したあとのメッセージは、その端末では見られません。画面のロックを開けられる人がいれば、これまでの会話は見られたおそれがあります。\n\nなくした端末なら、先に Apple Account から外してください。残っていると、新しい復元コードがその端末にも届くことがあります。\n\n復元コードは新しくなります。紙に書いたものは書き直してください。") }
    }

    private func load() async {
        do { try await store.loadKeys() } catch is CancellationError {} catch { problem = error.localizedDescription }
    }

    private func remove(_ device: Leaving) {
        (busy, problem) = (true, nil)
        Task {
            defer { busy = false }
            guard await confirmOwner("端末を外します") else { return }
            do {
                if try await !store.remove(devices: [device.key]) {
                    problem = "端末は外しました。ただし、この端末に復元コードがないため、コードは前のままです。「復元コード」で紙のコードを入力してから、作り直してください。"
                }
            } catch { problem = error.localizedDescription }
        }
    }
}

/// The server shows another key for me than this device knows.
private struct MyDoubtNotice: View {
    @Environment(Store.self) private var store
    @State private var asked: String?
    @State private var problem: String?

    var body: some View {
        if let doubt = store.myDoubt {
            Section {
                VStack(alignment: .leading, spacing: 8) {
                    Label(doubt == .mismatch ? "あなたの情報を確かめられません" : "この端末の記録がなくなりました", systemImage: "exclamationmark.shield").font(.headline)
                    if case .newKey(let list) = doubt {
                        Text("ほかの端末のアカウントの画面で「確認番号」を見て、下と同じなら続けてください。違うときは、だれかがあなたになりすましているおそれがあります。").font(.callout)
                        if let me = store.me, let number = store.number(of: me, list) { Text(number).monospacedDigit().font(.headline) }
                        Button("同じだった") { asked = list }.buttonStyle(.bordered)
                        Problem(text: problem)
                    } else {
                        Text("サーバーから届いた情報が、前と食い違っています。安全のため、直るまで使えません。").font(.callout)
                    }
                }
                .padding(.vertical, 4)
            }
            .confirmationDialog("確認番号は同じでしたか？", isPresented: .init(get: { asked != nil }, set: { if !$0 { asked = nil } }), titleVisibility: .visible, presenting: asked) { list in
                Button("同じだった") {
                    problem = nil
                    Task { do { try await store.acceptMyNewKey(list) } catch { problem = error.localizedDescription } }
                }
            }
        }
    }
}

/// Seen on my other devices when someone wants to begin again without my key.
struct RestartNotice: View {
    @Environment(Store.self) private var store
    @State private var problem: String?

    var body: some View {
        if let restart = store.keys?.restart, restart.device != store.thisDevice {
            Section {
                VStack(alignment: .leading, spacing: 8) {
                    Label("別の端末が、このアカウントを使い始めようとしています", systemImage: "exclamationmark.shield").font(.headline)
                    Text("覚えがなければ、止めてください。止めないと、\(restart.ready.day) \(restart.ready.clock)から、この端末は使えなくなります。").font(.callout)
                    Button("止める", role: .destructive) {
                        problem = nil
                        Task { do { try await store.stopStartingOver() } catch { problem = error.localizedDescription } }
                    }
                    .buttonStyle(.bordered)
                    Problem(text: problem)
                }
                .padding(.vertical, 4)
            }
        }
    }
}

/// The same as a question on whatever is in front: there is only a day to say no.
struct IntruderWarning: ViewModifier {
    @Environment(Store.self) private var store
    @State private var id = UUID()
    @State private var problem: String?
    var isSheet = true

    private var inFront: Bool { isSheet ? store.sheets.last == id : store.sheets.isEmpty }

    func body(content: Content) -> some View {
        content
            .onAppear { if isSheet { store.sheets.append(id) } }
            .onDisappear { store.sheets.removeAll { $0 == id } }
            .alert("別の端末が、このアカウントを使い始めようとしています", isPresented: .init(
                get: { inFront && store.intruder != nil }, set: { if !$0, inFront { store.seenRestart = store.keys?.restart } }), presenting: store.intruder) { _ in
                Button("止める", role: .destructive) {
                    Task { do { try await store.stopStartingOver() } catch { problem = error.localizedDescription } }
                }
                Button("自分がしている", role: .cancel) {}
            } message: { Text("覚えがなければ、止めてください。止めないと、\($0.ready.day) \($0.ready.clock)から、この端末は使えなくなります。") }
            .alert("止められませんでした", isPresented: .init(get: { problem != nil }, set: { if !$0 { problem = nil } })) {
                // Asks again, because it is still going on.
                Button("OK") { store.seenRestart = nil }
            } message: { Text(problem ?? "") }
    }
}

/// Reads the code of a new device and signs for it.
struct AddDeviceView: View {
    /// The key from a link that opened the app.
    var opened: String?
    @Environment(Store.self) private var store
    @Environment(\.dismiss) private var dismiss
    @State private var text = ""
    @State private var photo: PhotosPickerItem?
    @State private var scanning = false
    @State private var found: MyKeys.Device?
    @State private var looked = false
    @State private var problem: String?
    @State private var busy = false

    var body: some View {
        Form {
            Section {
                #if os(iOS)
                if DataScannerViewController.isSupported {
                    Button("QR コードを読み取る", systemImage: "qrcode.viewfinder") { scanning = true }
                }
                #endif
                PhotosPicker(selection: $photo, matching: .images) { Label("写真の QR コードを読み取る", systemImage: "photo") }
                TextField("端末のコードを貼り付け", text: $text).autocorrectionDisabled()
                    #if os(iOS)
                    .textInputAutocapitalization(.never)
                    #endif
                    .onChange(of: text) { if let key = DeviceCode.key(in: text) { look(up: key) } }
            } footer: {
                Text("新しい端末でログインすると、QR コードが出ます。追加できるのは、自分の手元にある端末だけです。人から送られてきたコードは、絶対に使わないでください。")
            }
            if busy { ProgressView() }
            if let problem { Section { Problem(text: problem) } }
        }
        .formStyle(.grouped)
        .navigationTitle("新しい端末を追加")
        .inlineTitle()
        .onAppear {
            guard let opened, !looked else { return }
            looked = true
            look(up: opened)
        }
        #if os(iOS)
        .navigationDestination(isPresented: $scanning) {
            ScanView(hint: "新しい端末の QR コードを映してください。", mistake: "端末を追加する QR コードではありません。") { text in
                guard let key = DeviceCode.key(in: text) else { return false }
                scanning = false
                look(up: key)
                return true
            }
        }
        #endif
        .onChange(of: photo) { _, item in
            guard let item else { return }
            photo = nil
            Task {
                let data = try? await item.loadTransferable(type: Data.self)
                let texts = await Task.detached { data.map(QRCode.read) ?? [] }.value
                if let key = texts.lazy.compactMap(DeviceCode.key).first { look(up: key) } else { problem = "端末を追加する QR コードが見つかりませんでした。" }
            }
        }
        .confirmationDialog("この\(found?.name ?? "")を追加しますか？", isPresented: .init(
            get: { found != nil }, set: { if !$0 { found = nil } }), titleVisibility: .visible, presenting: found) { device in
            Button("追加する") { allow(device) }
        } message: { Text("\($0.added.day) \($0.added.clock)にログインした端末です。追加すると、この端末と同じように、あなたのトークを読み書きできます。今の端末を手放すときは、先にログアウトしてください。\(opened == nil ? "" : "人から送られてきたリンクで開いたときは、追加しないでください。")") }
    }

    private func look(up key: String) {
        run {
            guard let device = try await store.loadKeys().devices.first(where: { $0.key == key }) else {
                throw APIError(status: 1, text: "このコードの端末は、あなたのアカウントにログインしていません。")
            }
            if device.active { throw APIError(status: 1, text: "この端末は、もう追加されています。") }
            found = device
        }
    }

    private func allow(_ device: MyKeys.Device) {
        run {
            guard await confirmOwner("新しい端末を追加します") else { text = ""; return }
            try await store.allow(device.key)
            dismiss()
        }
    }

    private func run(_ work: @escaping () async throws -> Void) {
        (busy, problem) = (true, nil)
        Task {
            defer { busy = false }
            do { try await work() } catch { problem = error.localizedDescription }
        }
    }
}

struct RecoveryCodeView: View {
    @Environment(Store.self) private var store
    @State private var code: String?
    @State private var asked = false
    @State private var typing = false
    @State private var renewing = false
    @State private var busy = false
    @State private var problem: String?

    var body: some View {
        Form {
            if let code {
                Section { CodeText(code: code) } footer: { Text(recoveryExplanation) }
                Section { Button("コードを作り直す", role: .destructive) { renewing = true }.disabled(busy) }
            } else if asked, let keys = store.keys, store.currentCode(keys) == nil {
                Section { Button("紙のコードを入力") { typing = true } } footer: {
                    Text("この端末には復元コードがありません。紙に書いたコードを入力すると、ここで見たり、作り直したりできます。")
                }
            } else {
                Section { Button("復元コードを表示") { Task { await show() } }.disabled(busy) } footer: { Text(recoveryExplanation) }
            }
            if let problem { Section { Problem(text: problem) } }
        }
        .formStyle(.grouped)
        .navigationTitle("復元コード")
        .inlineTitle()
        .sheet(isPresented: $typing, onDismiss: { Task { await show() } }) { TypeCodeView(title: "復元コード") { try await store.keep(code: $0) }.modifier(IntruderWarning()) }
        .confirmationDialog("コードを作り直しますか？", isPresented: $renewing, titleVisibility: .visible) {
            Button("作り直す", role: .destructive) {
                // Gone from here first: if the answer is lost, it may be the old one already.
                (code, problem, busy) = (nil, nil, true)
                Task {
                    defer { busy = false }
                    do { try await store.renewCode() } catch { problem = error.localizedDescription }
                }
            }
        } message: { Text("今のコードは使えなくなります。") }
        .onChange(of: store.keys?.sealed) { code = nil }
    }

    private func show() async {
        problem = nil
        do {
            let keys = try await store.loadKeys()
            guard store.currentCode(keys) != nil else { asked = true; return }
            // It may have been replaced while the owner was asked.
            if await confirmOwner("復元コードを表示します"), let now = store.keys { code = store.currentCode(now) }
        } catch { problem = error.localizedDescription }
    }
}

let recoveryExplanation = "すべての端末をなくしたとき、このコードでアカウントに戻れます。運営も知らないので、なくすと教えられません。紙に書いて、家の安全な場所に置いてください。コードを知った人は、確認コードも手に入れると、あなたになりすませます。"

private struct CodeText: View {
    let code: String
    var body: some View {
        let groups = code.split(separator: "-").map(String.init)
        // Never cut off or shrunk: it gets copied by hand.
        ViewThatFits(in: .horizontal) {
            ForEach([4, 2, 1], id: \.self) { across in
                VStack(alignment: .leading, spacing: 8) {
                    ForEach(Array(stride(from: 0, to: groups.count, by: across)), id: \.self) { at in
                        Text(groups[at..<min(at + across, groups.count)].joined(separator: "  ")).fixedSize()
                    }
                }
            }
        }
        .font(.title2.monospaced().weight(.medium))
        .frame(maxWidth: .infinity).padding(.vertical, 12).textSelection(.enabled)
        .accessibilityElement().accessibilityLabel("復元コード")
        .accessibilityValue(code.map(String.init).joined(separator: " "))
    }
}

/// Shown once for every new code.
struct KeepCodeView: View {
    @Environment(Store.self) private var store

    var body: some View {
        ScrollView {
            VStack(spacing: 20) {
                Image(systemName: "lifepreserver").font(.largeTitle).foregroundStyle(.tint).padding(.top, 24)
                Text("復元コードを書き留めてください").font(.title2.bold()).multilineTextAlignment(.center)
                if let code = store.codeToKeep { CodeText(code: code).background(.quaternary.opacity(0.6), in: .rect(cornerRadius: 12)) }
                Text(recoveryExplanation).foregroundStyle(.secondary)
                Text("アカウントの画面の「スマホを替える・なくした」で、あとからも見られます。").foregroundStyle(.secondary)
                BigButton(title: "書き留めました") { store.codeIsKept() }
            }
            .frame(maxWidth: 420).padding(24).frame(maxWidth: .infinity)
        }
        .interactiveDismissDisabled()
        .frame(minWidth: 340, minHeight: 480)
    }
}

struct TypeCodeView: View {
    @Environment(\.dismiss) private var dismiss
    @State private var code = ""
    @State private var problem: String?
    @State private var busy = false
    let title: String
    let use: (String) async throws -> Void

    var body: some View {
        NavigationStack {
            Form {
                Section {
                    TextField("例: ABCD-EFGH-…", text: $code, axis: .vertical).font(.body.monospaced()).autocorrectionDisabled()
                        #if os(iOS)
                        .textInputAutocapitalization(.characters).keyboardType(.asciiCapable)
                        #endif
                } footer: { Text("4文字ずつ、7つに分かれたコードです。空白や「-」は、なくてもかまいません。") }
                if let problem { Section { Problem(text: problem) } }
            }
            .formStyle(.grouped)
            .navigationTitle(title)
            .inlineTitle()
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("閉じる") { dismiss() } }
                ToolbarItem(placement: .confirmationAction) {
                    if busy { ProgressView() } else { Button("決定", action: submit).disabled(code.isEmpty) }
                }
            }
        }
        .frame(minWidth: 340, minHeight: 280)
    }

    private func submit() {
        (busy, problem) = (true, nil)
        Task {
            defer { busy = false }
            do { try await use(code); dismiss() } catch { problem = error.localizedDescription }
        }
    }
}

/// How I sign in, and moving to a new phone number.
struct LoginsView: View {
    @Environment(Store.self) private var store
    @Environment(\.webAuthenticationSession) private var browser
    @State private var changing = false
    @State private var typing = false
    @State private var methods: SignInMethods?
    /// Which way to sign in is being changed.
    @State private var isMember = false
    /// The code was right, and the sheet is about to go.
    @State private var typed = false
    @State private var busy = false
    @State private var problem: String?

    var body: some View {
        Form {
            Section {
                LabeledContent("電話番号", value: store.keys?.phone ?? "なし")
                if store.keys?.apple == true { LabeledContent("Apple Account", value: "使えます") }
                if store.keys?.google == true { LabeledContent("Google アカウント", value: "Android で使えます") }
                if store.keys?.tachyon == true {
                    LabeledContent("TACHYON アカウント", value: "使えます")
                    Button("TACHYON の登録メールを確かめる") { Task { await look() } }.disabled(busy)
                } else if methods?.tachyon == true {
                    Button("TACHYON アカウントを追加") { Task { await begin(member: true) } }.disabled(busy)
                }
                // Also without phone numbers, when the rest of this page is not there.
                Problem(text: problem)
            } footer: {
                Text("新しい端末でログインするときの本人確認に使います。" + (store.keys?.tachyon == true ? "\n\nTACHYON のメールアドレスは、本人確認の後に TACHYON の画面に出ます。同じ画面で退会すると、このアカウントもすぐに消えます。" : ""))
            }
            // Without SMS, nobody could finish what this begins.
            if methods?.phone == false { Section { Text("電話番号でのログインは、まだ使えません。").foregroundStyle(.secondary) } } else { Section {
                if changing {
                    Proof(phoneOnly: true) { try await store.add(login: $0); changing = false }
                } else {
                    Button(store.keys?.phone == nil ? "電話番号を登録" : "新しい番号に変える") { Task { await begin(member: false) } }.disabled(busy)
                }
            } header: { Text(store.keys?.phone == nil ? "番号を登録" : "番号を変える") } footer: {
                Text("盗まれた端末から変えられないように、復元コードも使います。")
            } }
        }
        .formStyle(.grouped)
        .navigationTitle("ログイン方法")
        .inlineTitle()
        .task { _ = try? await store.loadKeys() }
        .task { methods = try? await API.call("GET", "/v1/methods", token: nil) }
        // The browser can only open once the sheet is gone.
        .sheet(isPresented: $typing, onDismiss: { if typed { typed = false; Task { await go() } } }) {
            TypeCodeView(title: "復元コード") { try await store.keep(code: $0); typed = true }.modifier(IntruderWarning())
        }
    }

    /// Tachyon does not tell us the address, and shows it on its own page. They can also leave there.
    private func look() async {
        (problem, busy) = (nil, true)
        defer { busy = false }
        do {
            try await Member.openAccount(browser, token: store.token)
            try await store.recheckMember()
        } catch { problem = error.localizedDescription }
    }

    /// The code on this device may be used only by its owner. Otherwise the one on paper is needed.
    private func begin(member: Bool) async {
        (problem, isMember, busy) = (nil, member, true)
        defer { busy = false }
        do {
            let now = try await store.loadKeys()
            if store.currentCode(now) == nil { typing = true } else if await confirmOwner(member ? "ログイン方法を追加します" : "ログインに使う電話番号を変えます") {
                await go()
            }
        } catch { problem = error.localizedDescription }
    }

    private func go() async {
        guard isMember else { return changing = true }
        busy = true
        defer { busy = false }
        do {
            if let ticket = try await Member.signIn(browser) { try await store.add(login: ticket) }
        } catch { problem = error.localizedDescription }
    }
}

struct SignOutButton: View {
    @Environment(Store.self) private var store
    @State private var asking = false
    @State private var busy = false
    @State private var problem: String?
    /// Some of what was said is only on this device.
    @State private var state = Talk.Kept(kept: true, handed: true)

    private var last: Bool { (store.mine?.active.count ?? 1) <= 1 }

    var body: some View {
        Button("この端末からログアウト", role: .destructive) {
            busy = true
            Task {
                state = await store.everythingIsKept()
                (busy, asking) = (false, true)
            }
        }
            .disabled(busy)
            .confirmationDialog("ログアウトしますか？", isPresented: $asking, titleVisibility: .visible) {
                Button("ログアウト", role: .destructive) {
                    busy = true
                    Task {
                        defer { busy = false }
                        do { try await store.signOut() } catch { problem = error.localizedDescription }
                    }
                }
            } message: {
                Text((state.handed ? "" : "ほかの端末に、これまでの会話がまだ届いていません。先にその端末でアプリを開き、会話が出るまで待ってください。\n\n") + (state.kept ? "" : "この端末の会話を、まだ全部は控えに入れられていません。通信できる場所でやり直すと、失わずに済みます。\n\n") + (store.hasUnsent ? "まだ送れていないメッセージと、書きかけの文は消えます。" : "") + (last ? "使っている端末はこれだけです。先に復元コードを書き留めてください。コードがないと、これまでのトークは見られなくなります。" : "この端末を一覧から外します。もう一度使うには、ほかの端末からの追加か、復元コードが必要です。同じ Apple Account で iCloud キーチェーンを使っている間は、確認コードと画面のロックだけで入れます。端末を人に渡すときは、Apple Account からもサインアウトしてください。"))
            }
            .alert("ログアウトできませんでした", isPresented: .init(get: { problem != nil }, set: { if !$0 { problem = nil } })) { Button("OK") {} } message: { Text(problem ?? "") }
    }
}

private struct CopyText: View {
    let text: String
    let label: String
    @State private var copied = false

    var body: some View {
        Button(copied ? "コピーしました" : label, systemImage: copied ? "checkmark" : "doc.on.doc") {
            copyText(text)
            copied = true
        }
        .buttonStyle(.borderless)
    }
}

/// Deleting the account, with a week to think again. Members of Tachyon leave there, and at once.
struct DeleteAccountView: View {
    @Environment(Store.self) private var store
    @Environment(\.webAuthenticationSession) private var browser
    @State private var asking = false
    @State private var busy = false
    @State private var problem: String?

    private var isMember: Bool { store.keys?.tachyon == true }

    var body: some View {
        Form {
            LeavingNotice()
            Section {
                Text("スマホを替えるだけなら、削除はいりません。「スマホを替える・なくした」から移せます。")
            }
            if isMember || store.keys?.leaves == nil {
                Section {
                    Button("アカウントを削除", role: .destructive) { if isMember { leave() } else { asking = true } }.disabled(busy)
                    Problem(text: problem)
                } footer: {
                    Text((isMember ? "TACHYON の画面を開きます。そこで退会すると、このアカウントもすぐに削除します。取り消せません。同じ画面の「すべての端末からログアウト」は、このアプリには効きません。端末は「スマホを替える・なくした」から外せます。" : "7日後に削除します。それまでは、どの端末からでも取り消せます。") + "\n\n名前、友だち、予定、預けた会話の控え、送った写真がサーバーから消えます。ID は、なりすましを見つけるための記録に残ります。友だちが受け取ったメッセージは、友だちの端末に残ります。" + (store.bots.isEmpty ? "" : "\n\nボットも止まり、元には戻せません。"))
                }
            }
        }
        .formStyle(.grouped)
        .navigationTitle("アカウントの削除")
        .inlineTitle()
        .confirmationDialog("7日後に削除しますか？", isPresented: $asking, titleVisibility: .visible) {
            Button("削除する", role: .destructive) {
                (busy, problem) = (true, nil)
                Task {
                    defer { busy = false }
                    guard await confirmOwner("アカウントを削除します") else { return }
                    do { try await store.askToDelete() } catch { problem = error.localizedDescription }
                }
            }
        }
    }

    private func leave() {
        (busy, problem) = (true, nil)
        Task {
            defer { busy = false }
            guard await confirmOwner("アカウントを削除します") else { return }
            do {
                try await Member.openAccount(browser, token: store.token)
                try await store.recheckMember()
            } catch { problem = error.localizedDescription }
        }
    }
}

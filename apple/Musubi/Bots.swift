import PhotosUI
import SwiftUI
#if os(iOS)
import VisionKit
#endif

/// Programs that chat with me, and only with me.
struct BotsView: View {
    @Environment(Store.self) private var store
    @State private var removing: User?

    var body: some View {
        Form {
            Section {
                ForEach(store.bots) { bot in
                    LabeledContent(bot.name) {
                        Button("削除", role: .destructive) { removing = bot }.buttonStyle(.borderless)
                    }
                }
                NavigationLink { AddBotView() } label: { Label("ボットを追加", systemImage: "plus") }
            } footer: {
                Text("自分のパソコンなどで動かすプログラムと、1対1で話せます。グループには入りません。")
            }
        }
        .formStyle(.grouped)
        .navigationTitle("ボット")
        .inlineTitle()
        .modifier(DeleteBot(bot: removing) { removing = nil })
    }
}

struct DeleteBot: ViewModifier {
    @Environment(Store.self) private var store
    @State private var problem: String?
    let bot: User?
    let done: () -> Void

    func body(content: Content) -> some View {
        content
            .confirmationDialog("\(bot?.name ?? "")を削除しますか？", isPresented: .init(
                get: { bot != nil }, set: { if !$0 { done() } }), titleVisibility: .visible, presenting: bot) { bot in
                Button("削除", role: .destructive) {
                    Task { do { try await store.remove(bot) } catch { problem = error.localizedDescription } }
                }
            } message: { _ in Text("ボットは止まり、元には戻せません。これまでの会話は残ります。") }
            .alert("削除できませんでした", isPresented: .init(get: { problem != nil }, set: { if !$0 { problem = nil } })) {
                Button("OK") {}
            } message: { Text(problem ?? "") }
    }
}

/// Reads the code on the bot's screen.
struct AddBotView: View {
    /// The code came with a link that opened the app.
    private let fromLink: Bool
    @Environment(Store.self) private var store
    @Environment(\.dismiss) private var dismiss
    @State private var text = ""
    @State private var code: String?
    @State private var name = ""
    @State private var photo: PhotosPickerItem?
    @State private var scanning = false
    @State private var problem: String?
    @State private var busy = false

    init(opened: String? = nil) {
        fromLink = opened != nil
        _code = State(initialValue: opened)
    }

    private var trimmed: String { name.trimmingCharacters(in: .whitespacesAndNewlines) }

    var body: some View {
        Form {
            if code == nil {
                Section {
                    #if os(iOS)
                    if DataScannerViewController.isSupported {
                        Button("QR コードを読み取る", systemImage: "qrcode.viewfinder") { scanning = true }
                    }
                    #endif
                    PhotosPicker(selection: $photo, matching: .images) { Label("写真の QR コードを読み取る", systemImage: "photo") }
                    TextField("ボットのコードを貼り付け", text: $text).autocorrectionDisabled()
                        #if os(iOS)
                        .textInputAutocapitalization(.never)
                        #endif
                        .onChange(of: text) { if let found = BotCode.find(in: text) { (code, text, problem) = (found, "", nil) } }
                } footer: {
                    Text("ボットを始めると、その画面に QR コードが出ます。自分で動かしているボットのコードだけを使ってください。人から送られてきたコードを使うと、書いたことをその人に読まれます。")
                }
            } else {
                Section {
                    TextField("名前", text: $name).onSubmit(add)
                } header: { Text("ボットの名前") } footer: {
                    Text("コードを読み取りました。名前は、サーバーにも保存されます。\(fromLink ? "人から送られてきたリンクで開いたときは、追加しないでください。書いたことをその人に読まれます。" : "")")
                }
                Section {
                    Button("追加する", action: add).disabled(trimmed.isEmpty || busy)
                    Button("コードを読み直す") { (code, problem) = (nil, nil) }.disabled(busy)
                }
            }
            if busy { ProgressView() }
            if let problem { Section { Problem(text: problem) } }
        }
        .formStyle(.grouped)
        .navigationTitle("ボットを追加")
        .inlineTitle()
        #if os(iOS)
        .navigationDestination(isPresented: $scanning) {
            ScanView(hint: "ボットの画面の QR コードを映してください。", mistake: "ボットを追加する QR コードではありません。") { text in
                guard let found = BotCode.find(in: text) else { return false }
                (scanning, code, problem) = (false, found, nil)
                return true
            }
        }
        #endif
        .onChange(of: photo) { _, item in
            guard let item else { return }
            (photo, busy, problem) = (nil, true, nil)
            Task {
                defer { busy = false }
                let data = try? await item.loadTransferable(type: Data.self)
                let texts = await Task.detached { data.map(QRCode.read) ?? [] }.value
                if let found = texts.lazy.compactMap(BotCode.find).first { (code, problem) = (found, nil) } else { problem = "ボットを追加する QR コードが見つかりませんでした。" }
            }
        }
    }

    private func add() {
        guard let code, !trimmed.isEmpty, !busy else { return }
        (busy, problem) = (true, nil)
        Task {
            defer { busy = false }
            guard await confirmOwner("ボットを追加します") else { return }
            do {
                _ = try await store.addBot(code, name: trimmed)
                dismiss()
            } catch let error as KeyError where error.word == "bad_code" {
                problem = "このコードは正しくありません。ボットの画面から、もう一度読み取ってください。"
            } catch { problem = error.localizedDescription }
        }
    }
}

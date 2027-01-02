import AVFoundation
import CoreImage.CIFilterBuiltins
import PhotosUI
import SwiftUI
#if os(iOS)
import VisionKit
#endif

/// Every way to add someone: show or read a QR code, send a link, or search by ID.
struct AddFriendView: View {
    @Environment(Store.self) private var store
    @Environment(\.dismiss) private var dismiss
    @State private var invite: Invite?
    @State private var problem: String?
    @State private var path: [Step] = []
    @State private var photo: PhotosPickerItem?
    @State private var notice: String?
    @State private var renewing = false
    @State private var reading = false
    @State private var arrived: User?
    let open: (String) -> Void

    private enum Step: Hashable { case scan, search, lookUp(Found.Source), person(Found) }

    var body: some View {
        NavigationStack(path: $path) {
            Form {
                Section {
                    MyCode(url: link, problem: problem) { await load() }
                } footer: {
                    if let invite {
                        Text("この QR コードかリンクを受け取った人は、\(invite.expires.day)まで、承認なしで友だちになれます。")
                    }
                }
                Section {
                    if let url = link {
                        ShareLink(item: url, message: Text("\(store.me?.name ?? "")です。「\(appName)」というアプリで、このリンクから友だちになれます。")) {
                            Label("招待リンクを送る", systemImage: "square.and.arrow.up")
                        }
                        CopyButton(url: url)
                    }
                    #if os(iOS)
                    if DataScannerViewController.isSupported {
                        NavigationLink(value: Step.scan) {
                            Label("QR コードを読み取る", systemImage: "qrcode.viewfinder")
                        }
                    }
                    #endif
                    PhotosPicker(selection: $photo, matching: .images) { [reading] in
                        Label(reading ? "写真を確認しています…" : "写真の QR コードを読み取る", systemImage: "photo")
                    }
                    .disabled(reading)
                    NavigationLink(value: Step.search) {
                        Label("ID かリンクで探す", systemImage: "magnifyingglass")
                    }
                }
                if invite != nil {
                    Section {
                        Button("QR コードとリンクを作り直す", role: .destructive) { renewing = true }
                    }
                }
            }
            .formStyle(.grouped)
            .navigationTitle("友だちを追加")
            .inlineTitle()
            .toolbar { ToolbarItem(placement: .cancellationAction) { Button("閉じる") { dismiss() } } }
            .navigationDestination(for: Step.self) { step in
                switch step {
                case .scan:
                    #if os(iOS)
                    // Replaces the scanner, so going back does not read the same code again.
                    ScanView(hint: "相手の QR コードを映してください。", mistake: "友だち追加用の QR コードではありません。") { text in
                        guard let code = Invite.code(in: text, inPerson: true) else { return false }
                        path = [.lookUp(.invite(code))]
                        return true
                    }
                    #endif
                case .search: SearchView { path.append(.person($0)) }
                case .lookUp(let source): LookUpView(source: source, open: finish)
                case .person(let found): PersonView(found: found, open: finish)
                }
            }
            .confirmationDialog("QR コードとリンクを作り直しますか？", isPresented: $renewing, titleVisibility: .visible) {
                Button("作り直す", role: .destructive) { Task { await load(renew: true) } }
            } message: { Text("これまでの QR コードとリンクは使えなくなります。すでに友だちになった人は、そのままです。友だちは、アカウントの画面から外せます。") }
            .alert(notice ?? "", isPresented: .init(get: { notice != nil }, set: { if !$0 { notice = nil } })) { Button("OK") {} }
        }
        .frame(minWidth: 340, minHeight: 520)
        .task { await load() }
        // Someone just used the code on this screen.
        .onChange(of: store.joined) { before, now in
            guard path.isEmpty, let user = now.first(where: { !before.contains($0) }) else { return }
            path = [.person(Found(source: .id(user.handle), user: user, status: .friends))]
            arrived = user
        }
        // Counts as seen only once it has really been on screen, not while this is closing.
        .task(id: arrived) {
            guard let arrived, (try? await Task.sleep(for: .seconds(1))) != nil else { return }
            Task { await store.seen(arrived) }
        }
        .onChange(of: photo) { _, item in
            guard let item else { return }
            photo = nil
            Task { await read(item) }
        }
    }

    /// My invite with the fingerprint of my key, which the server cannot swap.
    private var link: URL? {
        store.myFingerprint.flatMap { invite?.link(fingerprint: $0) }
    }

    private func load(renew: Bool = false) async {
        problem = nil
        do {
            invite = try await store.invite(renew: renew)
            if renew { notice = "新しい QR コードとリンクになりました。" }
        } catch is CancellationError {
        } catch {
            if renew { notice = error.localizedDescription } else { problem = error.localizedDescription }
        }
    }

    private func read(_ item: PhotosPickerItem) async {
        reading = true
        defer { reading = false }
        guard let data = try? await item.loadTransferable(type: Data.self) else {
            notice = "写真を読み込めませんでした。"
            return
        }
        let texts = await Task.detached { QRCode.read(data) }.value
        guard let code = texts.lazy.compactMap({ Invite.code(in: $0) }).first else {
            notice = texts.isEmpty ? "QR コードが見つかりませんでした。" : "友だち追加用の QR コードではありません。"
            return
        }
        path = [.lookUp(.invite(code))]
    }

    private func finish(_ roomId: String) {
        dismiss()
        open(roomId)
    }
}

/// My QR code, always dark on white so that any camera can read it.
private struct MyCode: View {
    @Environment(Store.self) private var store
    let url: URL?
    let problem: String?
    let retry: () async -> Void

    var body: some View {
        VStack(spacing: 12) {
            Group {
                if let url, let image = QRCode.image(url.absoluteString) {
                    Image(decorative: image, scale: 1).interpolation(.none).resizable().scaledToFit()
                        .accessibilityHidden(false)
                        .accessibilityLabel("あなたの QR コード")
                } else if let problem {
                    VStack(spacing: 8) {
                        Text(problem).fixedSize(horizontal: false, vertical: true).font(.callout).multilineTextAlignment(.center)
                        Button("もう一度試す") { Task { await retry() } }.buttonStyle(.borderless)
                    }
                } else {
                    ProgressView()
                }
            }
            .frame(maxWidth: problem == nil ? 200 : .infinity, minHeight: 200, maxHeight: problem == nil ? 200 : nil)
            .padding(16)
            .background(url == nil ? AnyShapeStyle(.quaternary) : AnyShapeStyle(.white), in: .rect(cornerRadius: 16))
            VStack(spacing: 2) {
                Text(store.me?.name ?? "").font(.headline)
                Text("@\(store.me?.handle ?? "")").font(.subheadline).foregroundStyle(.secondary).textSelection(.enabled)
            }
        }
        .frame(maxWidth: .infinity)
        .padding(.vertical, 8)
    }
}

private struct CopyButton: View {
    let url: URL
    @State private var copied = false

    var body: some View {
        Button {
            copyText(url.absoluteString)
            copied = true
        } label: {
            Label(copied ? "コピーしました" : "招待リンクをコピー", systemImage: copied ? "checkmark" : "link")
        }
        .task(id: copied) {
            guard copied else { return }
            try? await Task.sleep(for: .seconds(2))
            copied = false
        }
        .onChange(of: url) { copied = false }
    }
}

/// Finds someone by ID. A pasted invite link works here too.
private struct SearchView: View {
    @Environment(Store.self) private var store
    @State private var text = ""
    @State private var problem: String?
    @State private var busy = false
    @FocusState private var focused: Bool
    let show: (Found) -> Void

    private var trimmed: String { text.trimmingCharacters(in: .whitespacesAndNewlines) }

    var body: some View {
        Form {
            Section {
                TextField("ID または招待リンク", text: $text)
                    .autocorrectionDisabled()
                    .focused($focused)
                    #if os(iOS)
                    .textInputAutocapitalization(.never)
                    .keyboardType(.asciiCapable)
                    .submitLabel(.search)
                    #endif
                    .onSubmit(search)
            } footer: {
                Text("ID は、相手の「友だちを追加」の画面に出ています。")
            }
            if let problem {
                Section { Label(problem, systemImage: "exclamationmark.triangle").foregroundStyle(.red) }
            }
        }
        .formStyle(.grouped)
        .navigationTitle("ID かリンクで探す")
        .inlineTitle()
        .toolbar {
            ToolbarItem(placement: .confirmationAction) { 
                if busy { ProgressView() } else { Button("探す", action: search).disabled(trimmed.isEmpty) }
            }
        }
        .onAppear { focused = true }
        .onChange(of: text) { problem = nil }
    }

    private func search() {
        guard !trimmed.isEmpty, !busy else { return }
        busy = true
        Task {
            defer { busy = false }
            do {
                show(try await store.lookUp(Invite.code(in: trimmed).map(Found.Source.invite) ?? .id(trimmed)))
            } catch {
                problem = error.localizedDescription
                AccessibilityNotification.Announcement(error.localizedDescription).post()
            }
        }
    }
}

/// Opened by an invite link from outside the app.
struct InviteView: View {
    @Environment(Store.self) private var store
    @Environment(\.dismiss) private var dismiss
    let code: Invite.Code
    let open: (String) -> Void

    var body: some View {
        NavigationStack {
            LookUpView(source: .invite(code)) { dismiss(); open($0) }
                .toolbar { ToolbarItem(placement: .cancellationAction) { Button("閉じる") { dismiss() } } }
        }
        .frame(minWidth: 340, minHeight: 360)
        // Kept when the sign-in turned out to be over, to go on after the next one.
        .onDisappear { if store.token != nil, store.openedInvite == code { store.openedInvite = nil } }
    }
}

/// The people in a group. Those who are not friends yet can be added from here.
struct MembersView: View {
    @Environment(Store.self) private var store
    @Environment(\.dismiss) private var dismiss
    let room: Room
    let open: (String) -> Void
    @State private var title = ""
    @State private var problem: String?
    @State private var busy = false
    @State private var removing: User?
    @State private var leaving = false
    @State private var forgetting = false

    private var usable: Bool { store.stop(in: room) == nil && !busy }
    /// Someone in doubt can still be taken out.
    private func isInDoubt(_ member: User) -> Bool {
        if case .person(member, _) = store.stop(in: room) { !busy } else { false }
    }
    private var name: String { title.trimmingCharacters(in: .whitespacesAndNewlines) }

    var body: some View {
        NavigationStack {
            Form {
                Section("グループの名前") {
                    HStack {
                        TextField("グループの名前", text: $title).labelsHidden()
                        if !name.isEmpty, name != room.title {
                            Button("変更") { run { try await store.rename(room, to: name) } }.buttonStyle(.borderless)
                        }
                    }
                }
                .disabled(!usable)
                Section("メンバー") {
                    ForEach(room.members) { member in
                        HStack {
                            if member.id == store.me?.id || member.handle.isEmpty {
                                row(member)
                            } else {
                                NavigationLink { LookUpView(source: .id(member.handle)) { dismiss(); open($0) } } label: { row(member) }
                                Menu("\(member.name)さんのその他の操作", systemImage: "ellipsis") {
                                    Button("グループから外す", systemImage: "person.badge.minus", role: .destructive) { removing = member }
                                }
                                .labelStyle(.iconOnly).buttonStyle(.borderless).disabled(!usable && !isInDoubt(member))
                            }
                        }
                    }
                    NavigationLink { AddMembersView(room: room) } label: { Label("友だちを追加", systemImage: "person.badge.plus") }
                        .disabled(!usable)
                }
                Problem(text: problem)
                #if os(iOS)
                if store.stop(in: room) != .out { Section { MuteButton(room: room) } }
                #endif
                Section {
                    NavigationLink { ReportView(room: room) } label: { Text("通報") }
                    if store.stop(in: room) == .out {
                        Button("このトークを削除", role: .destructive) { forgetting = true }.disabled(busy)
                    } else {
                        Button("グループから退出", role: .destructive) { leaving = true }.disabled(busy)
                    }
                }
            }
            .formStyle(.grouped)
            .navigationTitle("グループ")
            .inlineTitle()
            .toolbar { ToolbarItem(placement: .cancellationAction) { Button("閉じる") { dismiss() } } }
            .confirmationDialog("\(removing?.name ?? "")さんをグループから外しますか？", isPresented: .init(
                get: { removing != nil }, set: { if !$0 { removing = nil } }), titleVisibility: .visible, presenting: removing) { member in
                Button("外す", role: .destructive) { run { try await store.remove(member, from: room) } }
            } message: { _ in Text("これから先の会話は、読めなくなります。") }
            .confirmationDialog("このトークを削除しますか？", isPresented: $forgetting, titleVisibility: .visible) {
                Button("削除", role: .destructive) {
                    run {
                        try await store.forget(room)
                        dismiss()
                    }
                }
            } message: { Text("あなたのすべての端末と、預けた控えから消えます。元には戻せません。ほかのメンバーの会話は、そのまま残ります。") }
            .confirmationDialog("このグループから退出しますか？", isPresented: $leaving, titleVisibility: .visible) {
                Button("退出", role: .destructive) {
                    run {
                        try await store.leave(room)
                        dismiss()
                    }
                }
            } message: { Text("この端末の一覧から消えます。ほかのメンバーには、退出したことが表示されます。") }
        }
        .frame(minWidth: 340, minHeight: 420)
        .onAppear { title = room.title }
        .onChange(of: room.title) { title = room.title }
    }

    private func run(_ work: @escaping () async throws -> Void) {
        (busy, problem) = (true, nil)
        Task {
            defer { busy = false }
            do { try await work() } catch { problem = error.localizedDescription }
        }
    }

    private func row(_ member: User) -> some View {
        HStack(spacing: 12) {
            Avatar(name: member.name, id: member.id)
            VStack(alignment: .leading) {
                Text(member.name).font(.headline)
                Text(note(member)).font(.subheadline).foregroundStyle(.secondary)
            }
            Spacer(minLength: 0)
        }
    }

    private func note(_ member: User) -> String {
        if member.id == store.me?.id { return "自分" }
        return store.friends.contains { $0.id == member.id } ? "友だち" : member.handle.isEmpty ? "" : "@\(member.handle)"
    }
}

private struct AddMembersView: View {
    @Environment(Store.self) private var store
    @Environment(\.dismiss) private var dismiss
    let room: Room
    @State private var picked: Set<String> = []
    @State private var problem: String?
    @State private var busy = false

    private var others: [User] { store.friends.filter { friend in !friend.isBot && !room.members.contains { $0.id == friend.id } } }

    var body: some View {
        Form {
            Section { FriendPicker(friends: others, picked: $picked) } footer: {
                Text(others.isEmpty ? "追加できる友だちはいません。" : "追加した人は、これから先の会話と、いまある投票と予定を読めます。")
            }
            Problem(text: problem)
        }
        .formStyle(.grouped)
        .navigationTitle("友だちを追加")
        .inlineTitle()
        .toolbar {
            ToolbarItem(placement: .confirmationAction) {
                if busy { ProgressView() } else { Button("追加", action: add).disabled(picked.isEmpty) }
            }
        }
    }

    private func add() {
        (busy, problem) = (true, nil)
        Task {
            defer { busy = false }
            do {
                try await store.add(Array(picked), to: room)
                dismiss()
            } catch { problem = error.localizedDescription }
        }
    }
}

/// Finds a person, then shows them.
private struct LookUpView: View {
    @Environment(Store.self) private var store
    @State private var found: Found?
    @State private var problem: APIError?
    let source: Found.Source
    let open: (String) -> Void

    var body: some View {
        Group {
            if let found {
                PersonView(found: found, open: open)
            } else if let problem {
                ContentUnavailableView {
                    Label("開けませんでした", systemImage: "person.crop.circle.badge.exclamationmark")
                } description: { Text(problem.text) } actions: {
                    // An invite that has ended stays that way.
                    if problem.status != 404 { Button("もう一度試す") { Task { await load() } } }
                }
            } else {
                ProgressView()
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .navigationTitle("友だちを追加")
        .inlineTitle()
        .task { await load() }
    }

    private func load() async {
        problem = nil
        do { found = try await store.lookUp(source) } catch is CancellationError {} catch {
            problem = error as? APIError ?? APIError(status: 0, text: error.localizedDescription)
        }
    }
}

/// Shows who was found before anything is sent to them.
struct PersonView: View {
    @Environment(Store.self) private var store
    @Environment(\.theme) private var theme
    @State private var busy = false
    @State private var problem: String?
    @State private var asked = false
    let found: Found
    let open: (String) -> Void

    /// Follows the live list, so an answer from the other person shows at once.
    private var status: Found.Status {
        if found.status == .me { return .me }
        if store.friends.contains(where: { $0.id == found.user.id }) { return .friends }
        if store.requests.contains(where: { $0.id == found.user.id }), !found.byInvite { return .asking }
        if asked { return .asked }
        // An invite can still settle a request that is waiting.
        return found.byInvite || found.status == .friends || found.status == .asking ? .none : found.status
    }

    var body: some View {
        ScrollView {
            VStack(spacing: 20) {
                Avatar(name: found.user.name, id: found.user.id).scaleEffect(1.6).padding(.vertical, 24)
                VStack(spacing: 4) {
                    Text(found.user.name).font(.title2.bold())
                    Text("@\(found.user.handle)").foregroundStyle(.secondary)
                    if found.user.id != store.me?.id, store.hasMet(found.user.id) {
                        Label("会って確認しました", systemImage: "checkmark.shield").font(.subheadline).foregroundStyle(.secondary)
                    }
                }
                .multilineTextAlignment(.center)
                action
                if let problem { Text(problem).font(.callout).foregroundStyle(.red).multilineTextAlignment(.center) }
            }
            .frame(maxWidth: 360)
            .padding(24)
            .frame(maxWidth: .infinity)
        }
        .navigationTitle(status == .friends ? "友だち" : "友だちを追加")
        .inlineTitle()
    }

    @ViewBuilder private var action: some View {
        switch status {
        case .me:
            Text("これはあなたです。").foregroundStyle(.secondary)
        case .friends:
            if let room = store.directRoom(with: found.user.id) {
                Text("友だちです。").foregroundStyle(.secondary)
                button("トークを開く") { open(room.id) }
            } else {
                ProgressView()
            }
        case .asked:
            Text("友だち申請を送りました。相手が承認すると、トークを始められます。")
                .foregroundStyle(.secondary).multilineTextAlignment(.center)
        case .asking:
            Text("友だち申請が届いています。").foregroundStyle(.secondary)
            button("承認") { await add() }
        case .none:
            button(found.byInvite ? "友だちになる" : "友だち申請を送る") { await add() }
        }
    }

    private func button(_ title: String, _ work: @escaping () async -> Void) -> some View {
        Button {
            busy = true
            Task {
                await work()
                busy = false
            }
        } label: {
            Text(title).frame(maxWidth: .infinity).padding(.vertical, 4)
        }
        .buttonStyle(.borderedProminent).tint(theme.fill).controlSize(.large).disabled(busy)
    }

    private func add() async {
        problem = nil
        do { asked = try await !store.add(found) } catch { problem = error.localizedDescription }
    }
}

#if os(iOS)
struct ScanView: View {
    @Environment(\.openURL) private var openURL
    @Environment(\.scenePhase) private var phase
    @State private var allowed: Bool?
    @State private var wrong = false
    let hint: String
    let mistake: String
    /// True once it has what it needs.
    let read: (String) -> Bool

    var body: some View {
        Group {
            switch allowed {
            case true?:
                Scanner { text in
                    if read(text) { return true }
                    wrong = true
                    return false
                }
                .ignoresSafeArea(edges: .bottom)
                .overlay(alignment: .bottom) {
                    Text(wrong ? mistake : hint)
                        .padding(.horizontal, 16).padding(.vertical, 10)
                        .background(.regularMaterial, in: .capsule).padding(24)
                }
                .task(id: wrong) {
                    guard wrong else { return }
                    AccessibilityNotification.Announcement(mistake).post()
                    try? await Task.sleep(for: .seconds(3))
                    wrong = false
                }
            case false?:
                ContentUnavailableView {
                    Label("カメラを使えません", systemImage: "camera")
                } description: { Text("設定で、カメラの使用を許可してください。") } actions: {
                    Button("設定を開く") { openURL(URL(string: UIApplication.openSettingsURLString)!) }
                }
            case nil:
                ProgressView()
            }
        }
        .navigationTitle("QR コードを読み取る")
        .inlineTitle()
        .task(id: phase) {
            if phase == .active { allowed = await AVCaptureDevice.requestAccess(for: .video) }
        }
    }
}

/// The system's scanner. `read` returns true once it has what it needs.
private struct Scanner: UIViewControllerRepresentable {
    let read: (String) -> Bool

    func makeCoordinator() -> Coordinator { Coordinator(read: read) }

    func makeUIViewController(context: Context) -> DataScannerViewController {
        let scanner = DataScannerViewController(recognizedDataTypes: [.barcode(symbologies: [.qr])], isHighlightingEnabled: true)
        scanner.delegate = context.coordinator
        return scanner
    }

    func updateUIViewController(_ scanner: DataScannerViewController, context: Context) {
        context.coordinator.read = read
        if !context.coordinator.done, !scanner.isScanning { try? scanner.startScanning() }
    }

    static func dismantleUIViewController(_ scanner: DataScannerViewController, coordinator: Coordinator) { scanner.stopScanning() }

    @MainActor final class Coordinator: DataScannerViewControllerDelegate {
        var read: (String) -> Bool
        var done = false
        init(read: @escaping (String) -> Bool) { self.read = read }

        func dataScanner(_ scanner: DataScannerViewController, didAdd added: [RecognizedItem], allItems: [RecognizedItem]) {
            for case .barcode(let code) in added where !done {
                guard let text = code.payloadStringValue, read(text) else { continue }
                done = true
                scanner.stopScanning()
            }
        }
    }
}
#endif

enum QRCode {
    static func image(_ text: String) -> CGImage? {
        let filter = CIFilter.qrCodeGenerator()
        filter.message = Data(text.utf8)
        filter.correctionLevel = "M"
        guard let output = filter.outputImage else { return nil }
        return CIContext().createCGImage(output, from: output.extent)
    }

    static func read(_ data: Data) -> [String] {
        guard let image = CIImage(data: data, options: [.applyOrientationProperty: true]) else { return [] }
        let detector = CIDetector(ofType: CIDetectorTypeQRCode, context: nil, options: [CIDetectorAccuracy: CIDetectorAccuracyHigh])
        return (detector?.features(in: image) ?? []).compactMap { ($0 as? CIQRCodeFeature)?.messageString }
    }
}

func copyText(_ text: String) {
    #if os(iOS)
    UIPasteboard.general.string = text
    #else
    NSPasteboard.general.clearContents()
    NSPasteboard.general.setString(text, forType: .string)
    #endif
}

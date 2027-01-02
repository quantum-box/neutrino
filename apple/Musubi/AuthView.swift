import AuthenticationServices
import SwiftUI

/// Prove a phone number or an account elsewhere, then go on to the account behind it or make one.
struct AuthView: View {
    @Environment(Store.self) private var store
    @State private var ticket: Ticket?

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 20) {
                if let ticket {
                    if ticket.user == nil { Newcomer(ticket: ticket) { self.ticket = nil } } else { Welcome(ticket: ticket) { self.ticket = $0 } }
                } else {
                    Heading(title: "\(appName)へようこそ", text: welcome)
                    Proof { ticket = $0 }
                }
            }
            .frame(maxWidth: 380).padding(24).frame(maxWidth: .infinity)
        }
        .defaultScrollAnchor(.center)
    }

    private var welcome: String {
        if store.wasEnded { return "ログインが終わりました。ほかの端末から外されたか、始め直しを止められたか、アカウントが削除された可能性があります。使うには、もう一度ログインしてください。" }
        return store.openedInvite == nil ? "家族や友だちとのトークと予定を、ひとつに。" : "招待を受け取りました。ログインすると、続きを開きます。"
    }
}

/// Nobody uses this number yet. Someone with a new number must not end up with a second account.
private struct Newcomer: View {
    @Environment(Store.self) private var store
    @State private var isNew = false
    @State private var typing = false
    @State private var code = ""
    @State private var found: Findings?
    @State private var problem: String?
    @State private var busy = false
    let ticket: Ticket
    let back: () -> Void

    var body: some View {
        if isNew { NewAccount(ticket: ticket, back: back) } else if let found {
            Heading(title: "あなたのアカウントですか？", text: "復元コードで見つかりました。")
            Person(name: found.name, handle: found.handle)
            Text(ticket.isPhone ? "続けると、これからはこの電話番号でログインします。前の番号では入れなくなります。" : "続けると、これからはこの\(ticket.place)でもログインできます。前の電話番号でも、まだ入れます。手放した番号なら、あとで「ログイン方法」から変えてください。")
                .font(.callout).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            Problem(text: problem)
            Going(title: "このアカウントに戻る", busy: busy, account: found.account, handle: found.handle, problem: $problem) { comeBack(found) }
            Button("戻る") { self.found = nil }.buttonStyle(.plain).foregroundStyle(.tint).disabled(busy).frame(maxWidth: .infinity, minHeight: 44)
        } else {
            Heading(title: ticket.isPhone ? "はじめての番号です" : "はじめてのログインです", text: "この\(ticket.place)のアカウントは、まだありません。")
            BigButton(title: "新しくはじめる") { isNew = true }
            Text(ticket.isPhone ? "前から使っている方は、新しくはじめないでください。前のスマホが使えるなら、先にそちらの「ログイン方法」で番号を変えます。前の番号が使えるなら、その番号でログインします。どちらもなければ、復元コードを使います。" : "前から使っている方は、新しくはじめないでください。前と同じ方法でログインするか、復元コードを使います。")
                .font(.callout).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            Button("復元コードがある") { typing = true }.buttonStyle(.plain).foregroundStyle(.tint).frame(maxWidth: .infinity, minHeight: 44)
                .sheet(isPresented: $typing) {
                    TypeCodeView(title: "復元コード") { typed in
                        found = try await store.find(byCode: typed)
                        code = typed
                    }
                }
            Button("前からのアカウントでログイン", action: back).buttonStyle(.plain).foregroundStyle(.tint).frame(maxWidth: .infinity, minHeight: 44)
        }
    }
}

private extension Newcomer {
    func comeBack(_ found: Findings) {
        (busy, problem) = (true, nil)
        Task {
            defer { busy = false }
            do { try await store.comeBack(to: found, with: ticket, code: code) } catch { problem = error.localizedDescription }
        }
    }
}

private struct Person: View {
    let name: String, handle: String
    var body: some View {
        VStack(spacing: 8) {
            Avatar(name: name)
            Text(name).font(.title3.bold())
            Text("@\(handle)").foregroundStyle(.secondary)
        }
        .frame(maxWidth: .infinity)
    }
}

private struct Heading: View {
    let title: String
    let text: String

    var body: some View {
        VStack(spacing: 8) {
            Text(title).font(.largeTitle.bold())
            Text(text).foregroundStyle(.secondary)
        }
        .multilineTextAlignment(.center).frame(maxWidth: .infinity)
    }
}

/// Asks for a phone number and the code sent to it, or for an account elsewhere.
struct Proof: View {
    @Environment(\.colorScheme) private var scheme
    @Environment(\.webAuthenticationSession) private var browser
    @State private var phone = ""
    @State private var code = ""
    @State private var sent = false
    /// Goes with the code. Only this device has it.
    @State private var request = ""
    @State private var sentAt = Date.now
    /// Only from a development server, for a phone that no SMS reaches.
    @State private var shown: String?
    @State private var methods: SignInMethods?
    @State private var nonce: String?
    @State private var problem: String?
    @State private var busy = false
    @State private var again = false
    @FocusState private var focus: Field?
    private enum Field { case phone, code }
    /// Adding a number to an account that is already signed in.
    var phoneOnly = false
    let done: (Ticket) async throws -> Void

    init(phoneOnly: Bool = false, done: @escaping (Ticket) async throws -> Void) {
        (self.phoneOnly, self.done) = (phoneOnly, done)
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 16) {
            if sent {
                Text(shown.map { "試験中のため、SMS は届きません。確認コードは \($0) です。" } ?? "\(phone) に確認コードを送りました。").fixedSize(horizontal: false, vertical: true)
                TextField("6桁の確認コード", text: $code)
                    .textContentType(.oneTimeCode).numbers()
                    .focused($focus, equals: .code).modifier(FieldStyle())
                    .task { focus = .code }
                    .onSubmit(check)
                    .onChange(of: code) { if code.count == 6 { check() } }
                Problem(text: problem)
                BigButton(title: "続ける", busy: busy, disabled: code.count < 6, action: check)
                HStack {
                    Button("番号を直す") { (sent, code, problem) = (false, "", nil) }
                    Spacer()
                    Button("もう一度送る", action: send).disabled(!again || busy)
                }
                .buttonStyle(.plain).foregroundStyle(.tint).frame(minHeight: 44)
                .task(id: sentAt) {
                    again = false
                    if (try? await Task.sleep(for: .seconds(30))) != nil { again = true }
                }
            } else if methods == nil, !phoneOnly {
                if let problem {
                    Problem(text: problem)
                    BigButton(title: "もう一度つなぐ") { Task { await ask() } }
                } else {
                    ProgressView("サーバーにつないでいます…").frame(maxWidth: .infinity, minHeight: 50)
                }
            } else {
                // Without SMS, nobody could finish what this begins.
                let hasPhone = phoneOnly || methods?.phone == true
                if hasPhone {
                    TextField("携帯電話の番号", text: $phone)
                        .textContentType(.telephoneNumber).numbers()
                        .focused($focus, equals: .phone).modifier(FieldStyle())
                        .onSubmit(send)
                }
                Problem(text: problem)
                if hasPhone { BigButton(title: "確認コードを受け取る", busy: busy, disabled: phone.isEmpty, action: send) }
                if methods?.apple == true, !phoneOnly { apple }
                if methods?.tachyon == true, !phoneOnly { BigButton(title: "TACHYON で続ける", busy: busy, action: member) }
                if !hasPhone, methods?.apple != true, methods?.tachyon != true { Text("このサーバーでは、まだこの端末からログインできません。").foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true) }
            }
        }
        .task { if !phoneOnly { await ask() } }
    }

    private func ask() async {
        problem = nil
        do { methods = try await API.call("GET", "/v1/methods", token: nil) } catch is CancellationError {} catch { problem = error.localizedDescription }
        if methods?.apple == true { await newNonce() }
    }

    private var apple: some View {
        SignInWithAppleButton(.continue) { $0.nonce = nonce } onCompletion: { result in
            guard case .success(let answer) = result, let credential = answer.credential as? ASAuthorizationAppleIDCredential,
                  let token = credential.identityToken else {
                if case .failure(let error) = result, (error as? ASAuthorizationError)?.code != .canceled { problem = "Apple での確認ができませんでした。" }
                return
            }
            run {
                defer { Task { await newNonce() } }
                var ticket: Ticket = try await API.call("POST", "/v1/apple", token: nil, body: ["token": String(decoding: token, as: UTF8.self)])
                ticket.by = .apple
                try await done(ticket)
            }
        }
        .signInWithAppleButtonStyle(scheme == .dark ? .white : .black)
        .frame(height: 50).disabled(nonce == nil || busy)
    }

    private func member() {
        run { if let ticket = try await Member.signIn(browser) { try await done(ticket) } }
    }

    private func newNonce() async {
        let reply: [String: String]? = try? await API.call("POST", "/v1/apple/nonce", token: nil)
        nonce = reply?["nonce"]
    }

    private func send() {
        guard !phone.isEmpty else { return }
        run {
            let reply: [String: String] = try await API.call("POST", "/v1/phone", token: nil, body: ["phone": phone])
            (request, sent, sentAt, code, shown) = (reply["request"] ?? "", true, .now, "", reply["shown"])
        }
    }

    private func check() {
        guard code.count >= 6 else { return }
        run { try await done(API.call("POST", "/v1/phone/check", token: nil, body: ["request": request, "code": code.applyingTransform(.fullwidthToHalfwidth, reverse: false) ?? code])) }
    }

    private func run(_ work: @escaping () async throws -> Void) {
        guard !busy else { return }
        (busy, problem) = (true, nil)
        Task {
            defer { busy = false }
            do { try await work() } catch {
                problem = error.localizedDescription
                code = ""
                AccessibilityNotification.Announcement(error.localizedDescription).post()
            }
        }
    }
}

private struct NewAccount: View {
    @Environment(Store.self) private var store
    @State private var name = ""
    @State private var handle = ""
    /// Whether nobody has this ID yet, once the server said so.
    @State private var free: Bool?
    @State private var problem: String?
    @State private var busy = false
    @FocusState private var focus: Field?
    let ticket: Ticket
    let back: () -> Void

    private enum Field { case name, handle }

    var body: some View {
        Heading(title: "はじめまして", text: "トークに出る名前と、友だちがあなたを探すための ID を決めてください。どちらも、あとから変えられません。")
        VStack(spacing: 12) {
            TextField("名前", text: $name).autocorrectionDisabled()
                .focused($focus, equals: .name).submitLabel(.next).onSubmit { focus = .handle }.modifier(FieldStyle())
            if isLong { note("30文字までにしてください。", isWrong: true) }
            TextField("ID", text: $handle, prompt: Text("ID（例: hanako_24）"))
                .onChange(of: handle) { handle = Handle.typed(handle) }
                .focused($focus, equals: .handle).submitLabel(.done)
                .autocorrectionDisabled()
                #if os(iOS)
                .textInputAutocapitalization(.never).keyboardType(.asciiCapable)
                #endif
                .modifier(FieldStyle())
                .task(id: handle) {
                    free = nil
                    guard Handle.isRight(handle), (try? await Task.sleep(for: .milliseconds(400))) != nil else { return }
                    let said = await store.isFree(handle, for: ticket)
                    guard !Task.isCancelled else { return }
                    free = said
                    if let said { AccessibilityNotification.Announcement(said ? Handle.free : Handle.taken).post() }
                }
            note(mistake ?? (free == true ? Handle.free : Handle.rule), isWrong: mistake != nil)
        }
        Problem(text: problem)
        Going(title: "はじめる", busy: busy, disabled: name.isBlank || isLong || !Handle.isRight(handle) || free == false, account: ticket.account, handle: nil, problem: $problem, go: go)
        Button("最初に戻る", action: back).buttonStyle(.plain).foregroundStyle(.tint).frame(maxWidth: .infinity, minHeight: 44)
    }

    private var mistake: String? { Handle.problem(handle) ?? (free == false ? Handle.taken : nil) }

    private var isLong: Bool { name.trimmingCharacters(in: .whitespacesAndNewlines).unicodeScalars.count > 30 }

    private func note(_ text: String, isWrong: Bool) -> some View {
        Text(text).font(.footnote).foregroundStyle(isWrong ? AnyShapeStyle(.red) : AnyShapeStyle(.secondary))
            .fixedSize(horizontal: false, vertical: true).frame(maxWidth: .infinity, alignment: .leading)
    }

    private func go() {
        (busy, problem) = (true, nil)
        Task {
            defer { busy = false }
            do { try await store.signUp(with: ticket, handle: handle, name: name) } catch { problem = error.localizedDescription }
        }
    }
}

/// The number has an account. Numbers get new owners, so ask before going in.
private struct Welcome: View {
    @Environment(Store.self) private var store
    @State private var problem: String?
    @State private var busy = false
    let ticket: Ticket
    let use: (Ticket?) -> Void

    var body: some View {
        Heading(title: "あなたのアカウントですか？", text: "この\(ticket.place)には、すでにアカウントがあります。")
        Person(name: ticket.user?.name ?? "", handle: ticket.user?.handle ?? "")
        Problem(text: problem)
        Going(title: "自分のアカウント", busy: busy, account: ticket.account, handle: ticket.user?.handle, problem: $problem) { run { try await store.signIn(with: ticket) } }
        // Unlike numbers, the others are never given to somebody else.
        if ticket.isPhone {
            Button("ほかの人のアカウント") {
                run {
                    do { use(try await API.call("POST", "/v1/separate", token: nil, body: ["ticket": ticket.ticket])) } catch let error as APIError where error.status == 409 {
                        throw APIError(status: 409, text: "このアカウントは最近も使われているので、この番号ではまだ始められません。別の番号か、ほかのログイン方法を使ってください。")
                    }
                }
            }
            .buttonStyle(.plain).foregroundStyle(.tint).disabled(busy).frame(maxWidth: .infinity, minHeight: 44)
        }
        Button("最初に戻る") { use(nil) }.buttonStyle(.plain).foregroundStyle(.tint).frame(maxWidth: .infinity, minHeight: 44)
    }

    private func run(_ work: @escaping () async throws -> Void) {
        (busy, problem) = (true, nil)
        Task {
            defer { busy = false }
            do { try await work() } catch { problem = error.localizedDescription }
        }
    }
}

/// Asks before another account takes the place of the one that was used here.
private struct Going: View {
    @Environment(Store.self) private var store
    let title: String
    let busy: Bool
    var disabled = false
    let account: String
    let handle: String?
    @Binding var problem: String?
    let go: () -> Void
    @State private var asking = false
    @State private var change = Store.Switch.none

    var body: some View {
        BigButton(title: title, busy: busy, disabled: disabled) {
            do { change = try store.replaces(account, handle: handle) } catch { return problem = error.localizedDescription }
            if change == .none { go() } else { asking = true }
        }
        .confirmationDialog(change == .begunAnew ? "ご自分で、はじめ直しましたか？" : "別のアカウントに切り替えますか？", isPresented: $asking, titleVisibility: .visible) {
            Button(change == .begunAnew ? "はじめ直した" : "切り替える", role: .destructive, action: go)
        } message: {
            Text((change == .begunAnew ? "ID は同じですが、この端末で使っていたものとは別の、新しいアカウントです。覚えがなければ、だれかがあなたになりすましているおそれがあります。" : "この端末で前に使っていたアカウントとは別です。")
                + "前のアカウントのトーク、書きかけた文、まだ送れていないメッセージは、この端末から消えます。")
        }
    }
}

struct Problem: View {
    let text: String?
    var body: some View { if let text { Text(text).foregroundStyle(.red).font(.callout).fixedSize(horizontal: false, vertical: true) } }
}

struct BigButton: View {
    @Environment(\.theme) private var theme
    let title: String
    var busy = false
    var disabled = false
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            Group { if busy { ProgressView().controlSize(.small) } else { Text(title) } }.frame(maxWidth: .infinity).padding(.vertical, 6)
        }
        .buttonStyle(.borderedProminent).tint(theme.fill).controlSize(.large).disabled(disabled || busy)
    }
}

struct FieldStyle: ViewModifier {
    func body(content: Content) -> some View {
        content.textFieldStyle(.plain).padding(14)
            .background(.quaternary.opacity(0.6), in: .rect(cornerRadius: 12))
    }
}

private extension View {
    func numbers() -> some View {
        #if os(iOS)
        // The iPad shows this pad as a bubble, and the next tap only closes that: the button would need two.
        keyboardType(UIDevice.current.userInterfaceIdiom == .pad ? .numbersAndPunctuation : .phonePad)
        #else
        self
        #endif
    }
}

import CryptoKit
import SwiftUI

/// Several stickers of one character, drawn together. The server goes on with them when the app is closed, and then rings.
/// What it has is sealed with a key of the order that asked for it, and each is kept here as soon as it is fetched.
/// Android has the same in StickerSet.kt.
@MainActor @Observable final class StickerSet {
    enum Stage: String, Codable { case waiting, drawing, done, failed }
    /// `pose`: what the AI is told. `image`: without the words. `made`: with them.
    struct Piece: Identifiable {
        let id: Int
        var pose: String, words: String
        var stage = Stage.waiting
        var image: CGImage?, made: CGImage?, kept: OwnSticker?, trouble: String?
    }

    /// `left`: what is still to be fetched, from its number in the order to its number here.
    private struct Order: Codable { let id: String, key: String; var left: [Int: Int]; let isRedo: Bool; var isSent = false }
    /// `from`: a picture to go by.
    struct Asked: Codable, Sendable { let id: String, key: String, from: String?, wishes: [String]; var style: String? }
    /// `rings`: whether this device will hear of it.
    struct Progress: Decodable, Sendable { let pieces: [String], rings: Bool? }
    private struct SavedPiece: Codable { let pose: String, words: String, stage: Stage, kept: String?, trouble: String? }
    private struct Saved: Codable { let character: Data, redos: Int, pieces: [SavedPiece], orders: [Order] }

    static let mostRedos = 2, mostPose = 100
    private static let ideas = [
        ("おはよう", "朝日を浴びて、元気に片手を上げる"),
        ("おやすみ", "布団に入って、目を閉じて眠る"),
        ("ありがとう", "両手を胸の前で合わせて、うれしそうにほほえむ"),
        ("ごめんね", "申し訳なさそうに、頭を下げる"),
        ("りょうかい", "自信のある顔で、親指を立てる"),
        ("おつかれさま", "湯のみのお茶を、そっと差し出す"),
        ("やったー", "両手を上げて、跳びはねて喜ぶ"),
        ("だいすき", "大きなハートを抱きしめる"),
    ]
    /// The app is in the background. Whatever is fetched then, nobody would be rung for.
    static var isAway = false

    let character: CGImage
    private(set) var pieces = ideas.enumerated().map { Piece(id: $0.offset, pose: $0.element.1, words: $0.element.0) }
    private(set) var isBegun = false
    /// How many good ones may still be drawn anew.
    private(set) var redos = mostRedos
    private var orders: [Order] = []
    /// The server has all of it, so that the app may be closed.
    var isHandedOver: Bool { orders.allSatisfy(\.isSent) }
    private(set) var rings = false
    /// About all of it.
    private(set) var trouble: String?
    /// On screen, so that nobody has to be told.
    @ObservationIgnored var isShown = false
    var done: Int { pieces.count { $0.stage == .done } }
    var isBusy: Bool { pieces.contains { $0.stage == .drawing } }
    @ObservationIgnored private unowned let store: Store
    @ObservationIgnored private var following: Task<Void, Never>?
    @ObservationIgnored private var isStopped = false
    /// The character as it is saved. The talk knows it by this.
    @ObservationIgnored lazy var picture = Drawing.png(character)

    init(of character: CGImage, _ store: Store) { (self.character, self.store) = (character, store) }

    /// The server goes on.
    func stop() {
        isStopped = true
        following?.cancel()
    }

    /// Nobody wants the rest any more.
    func giveUp() {
        stop()
        store.keep(.set, nil)
        let (ids, store) = (orders.map(\.id), store)
        orders = []
        Task { for id in ids { try? await store.clearSet(id) } }
    }

    private func save() {
        guard !isStopped, let picture else { return }
        let saved = Saved(character: picture, redos: redos, pieces: pieces.map { SavedPiece(pose: $0.pose, words: $0.words, stage: $0.stage, kept: $0.kept?.id, trouble: $0.trouble) }, orders: orders)
        if let text = try? JSONEncoder().encode(saved) { store.keep(.set, String(decoding: text, as: UTF8.self)) }
    }

    static func restore(_ text: String, _ store: Store) -> StickerSet? {
        guard let saved = try? JSONDecoder().decode(Saved.self, from: Data(text.utf8)), let character = Drawing.decode(saved.character) else { return nil }
        let found = StickerSet(of: character, store)
        found.picture = saved.character
        (found.isBegun, found.redos, found.orders) = (true, saved.redos, saved.orders)
        found.pieces = saved.pieces.enumerated().map { at, p in
            let kept = store.stickers.first { $0.id == p.kept }
            let image = kept.flatMap { store.picture(of: $0, plain: true) }.flatMap { Drawing.decode($0) }
            let made = kept.flatMap { store.picture(of: $0) }.flatMap { Drawing.decode($0) }
            // Somebody may have deleted it among mine.
            let isGone = p.stage == .done && image == nil
            return Piece(id: at, pose: p.pose, words: p.words, stage: isGone ? .failed : p.stage, image: image, made: made, kept: kept, trouble: isGone ? "削除したスタンプです。" : p.trouble)
        }
        return found
    }

    func begin() {
        guard !isBegun else { return }
        isBegun = true
        ask(Array(pieces.indices), isRedo: false)
    }

    func edit(_ at: Int, pose: String, words: String) {
        let before = pieces[at]
        guard before.stage != .drawing else { return }
        let (pose, words) = (pose.trimmingCharacters(in: .whitespacesAndNewlines), words.trimmingCharacters(in: .whitespacesAndNewlines))
        if !pose.isEmpty { pieces[at].pose = pose }
        pieces[at].words = words
        if let image = before.image, before.words != words {
            Task { if await !put(at, image, isNew: false) { pieces[at].trouble = Self.unkept } }
        } else if isBegun { save() }
    }

    func drawAgain(_ at: Int) {
        let isGood = pieces[at].stage == .done
        guard pieces[at].stage != .drawing, !isGood || redos > 0 else { return }
        if isGood { redos -= 1 }
        ask([at], isRedo: isGood)
    }

    private static let unkept = "この端末に保存できませんでした。"
    static let lost = "時間がたったので、受け取れませんでした。もう一度お試しください。"
    /// No answer, or none that says anything about this order. It may have got there, and asking again does no harm.
    static func isPassing(_ error: any Error, isSent: Bool) -> Bool {
        let status = (error as? APIError)?.status ?? 0
        return [0, 500, 502, 504].contains(status) || isSent && [401, 408, 429, 503].contains(status)
    }
    static func random(_ n: Int) -> String { (0..<n).map { _ in String(format: "%02x", UInt8.random(in: .min ... .max)) }.joined() }

    private func ask(_ which: [Int], isRedo: Bool) {
        trouble = nil
        for at in which { (pieces[at].stage, pieces[at].trouble) = (.drawing, nil) }
        orders.append(Order(id: Self.random(16), key: Self.random(32), left: Dictionary(uniqueKeysWithValues: which.enumerated().map { ($0.offset, $0.element) }), isRedo: isRedo))
        // Before it is sent, so that it can be asked for whatever happens.
        save()
        follow()
        let store = store
        Task { await store.askToNotify() }
    }

    /// Only while the app is on screen. Otherwise nobody would be rung, because all was fetched already.
    func follow() {
        guard following == nil, !orders.isEmpty else { return }
        following = Task {
            // One may be asked for while the last line waits.
            while !orders.isEmpty, !isStopped {
                if !Self.isAway { for order in orders { await step(order) } }
                if orders.isEmpty { await store.maker.look(store) } else { try? await Task.sleep(for: .seconds(Self.isAway ? 1 : 2.5)) }
            }
            following = nil
            guard !isStopped else { return }
            if isShown { await Reminders.forgetStickers() } else { Reminders.tell(stickersMade: done > 0, order: "set") }
        }
    }

    private func change(_ order: Order) {
        if let at = orders.firstIndex(where: { $0.id == order.id }) { orders[at] = order }
        save()
    }

    private func step(_ first: Order) async {
        var order = first
        do {
            if !order.isSent {
                let character = character
                let from = await Task.detached { Drawing.png(character).map(Drawing.model)?.base64EncodedString() }.value ?? ""
                try await store.order(Asked(id: order.id, key: order.key, from: from, wishes: order.left.sorted { $0.key < $1.key }.map { pieces[$0.value].pose }))
                guard !isStopped else { return }
                order.isSent = true
                change(order)
            }
            if !order.left.isEmpty {
                let now = try await store.progress(of: order.id)
                guard !isStopped else { return }
                (rings, trouble) = (now.rings == true, nil)
                for (n, at) in order.left.sorted(by: { $0.key < $1.key }) {
                    switch now.pieces.indices.contains(n) ? now.pieces[n] : "" {
                    case "waiting": continue
                    case "done":
                        let (sealed, key) = (try await store.fetchSticker(n, of: order.id), order.key)
                        let image = await Task.detached { Self.open(sealed, key).flatMap { Drawing.decode($0) } }.value
                        guard !isStopped else { return }
                        if let image { if await !put(at, image, isNew: true) { failed(order, at, Self.unkept) } } else { failed(order, at, "この絵は表示できませんでした。") }
                        guard !isStopped else { return }
                    case "refused": failed(order, at, "この内容の絵は作れません。言葉を変えてお試しください。")
                    default: failed(order, at, "うまく作れませんでした。もう一度お試しください。")
                    }
                    order.left[n] = nil
                    change(order)
                }
            }
            if order.left.isEmpty {
                try await store.clearSet(order.id)
                guard !isStopped else { return }
                orders.removeAll { $0.id == order.id }
                save()
            }
        } catch {
            guard !isStopped, !(error is CancellationError) else { return }
            if Self.isPassing(error, isSent: order.isSent) { return trouble = error.localizedDescription }
            let why = order.isSent ? Self.lost : error.localizedDescription
            orders.removeAll { $0.id == order.id }
            if !order.isSent, order.left.count == pieces.count {
                // Nothing has begun.
                (isBegun, trouble) = (false, why)
                for at in pieces.indices { pieces[at].stage = .waiting }
                store.keep(.set, nil)
            } else {
                for at in order.left.values { failed(order, at, why) }
                save()
            }
        }
    }

    /// What the server has drawn, sealed with the key of the order.
    nonisolated static func open(_ sealed: Data, _ key: String) -> Data? {
        let digits = Array(key)
        let bytes = stride(from: 0, to: digits.count - 1, by: 2).compactMap { UInt8(String(digits[$0...$0 + 1]), radix: 16) }
        return (try? AES.GCM.SealedBox(combined: sealed)).flatMap { try? AES.GCM.open($0, using: SymmetricKey(data: bytes)) }
    }

    private func failed(_ order: Order, _ at: Int, _ why: String) {
        if order.isRedo { redos += 1 }
        (pieces[at].stage, pieces[at].trouble) = (pieces[at].image == nil ? .failed : .done, why)
    }

    /// In place of the one before, here and among mine.
    private func put(_ at: Int, _ image: CGImage, isNew: Bool) async -> Bool {
        let words = pieces[at].words
        let (made, picture, plain) = await Task.detached {
            let made = Drawing.sticker(image, words: words)
            return (made, made.flatMap(Drawing.png), Drawing.png(image))
        }.value
        // Or drawn anew meanwhile. That one gets the words.
        guard !isStopped, isNew || pieces[at].stage != .drawing else { return true }
        guard let picture, store.keep(words, picture: picture, plain: plain) else { return false }
        let old = pieces[at].kept
        (pieces[at].stage, pieces[at].image, pieces[at].made, pieces[at].kept, pieces[at].trouble) = (.done, image, made, store.stickers.first, nil)
        // The same picture has the same id.
        if let old, !pieces.contains(where: { $0.kept?.id == old.id }) { store.drop(old) }
        save()
        return true
    }
}

// MARK: On screen

struct StickerSetPage: View {
    @Environment(Store.self) private var store
    @Environment(\.theme) private var theme
    let set: StickerSet, close: () -> Void
    @State private var editing: Int?

    private var left: Int { store.maker.about?.left ?? 0 }
    private var about: String {
        if !set.isBegun { return "このキャラで、次の\(set.pieces.count)枚を描きます。押すと、ポーズと文字を変えられます。" }
        if set.isBusy, !set.isHandedOver { return "サーバーに頼んでいます。" }
        if set.isBusy { return "描いています（\(set.done)/\(set.pieces.count)枚）。数分かかります。" + (set.rings ? "アプリを閉じて大丈夫です。できたら通知します。" : "アプリを閉じても続けます。あとでまた開いてください。") }
        return "\(set.done)枚できました。" + (set.done == set.pieces.count ? "「自分のスタンプ」に入っています。" : "描けなかったものは、押すともう一度試せます。")
    }

    var body: some View {
        ScrollView {
            HStack(spacing: 12) {
                Character(image: set.character).frame(width: 84, height: 84)
                Text(about)
                Spacer(minLength: 0)
            }
            .padding(.horizontal, 16)
            LazyVGrid(columns: [GridItem(.adaptive(minimum: 150), spacing: 10, alignment: .top)], spacing: 10) {
                ForEach(set.pieces) { piece in
                    Button { editing = piece.id } label: { PieceCell(piece: piece) }
                        .buttonStyle(.plain).disabled(piece.stage == .drawing).accessibilityHint("ポーズと文字を変えます")
                }
            }
            .padding(.horizontal, 16).padding(.vertical, 8)
        }
        .safeAreaInset(edge: .bottom, spacing: 0) { bottom }
        .navigationTitle("\(set.pieces.count)枚セット")
        .inlineTitle()
        .sheet(isPresented: .init(get: { editing != nil }, set: { if !$0 { editing = nil } })) {
            if let editing { PieceEditor(set: set, at: editing) }
        }
        .onAppear { set.isShown = true }
        .onDisappear { set.isShown = false }
        .task {
            await Reminders.forgetStickers()
            await store.maker.look(store)
        }
    }

    private var bottom: some View {
        VStack(alignment: .leading, spacing: 8) {
            if let trouble = set.trouble { Text(trouble).font(.footnote).foregroundStyle(.red) }
            if !set.isBegun {
                // Where the price goes, once there is one.
                HStack {
                    Text("\(set.pieces.count)枚セット")
                    Spacer()
                    Text("試用中は無料").foregroundStyle(theme.accent)
                }
                .bold()
                note("気に入らない絵は、\(StickerSet.mostRedos)枚まで描き直せます。文字は何度でも変えられます。描いている間、アプリを閉じて大丈夫です。")
                button("\(set.pieces.count)枚を描く") { set.begin() }.disabled(!store.maker.canDraw || left < set.pieces.count)
                if store.maker.about != nil, left < set.pieces.count { note("今日の残りは\(left)枚なので、セットは作れません。明日の朝9時を過ぎると、また作れます。") }
            } else {
                note("描き直しは、あと\(set.redos)枚できます。絵を押してください。")
                if set.isHandedOver { button("トークに戻る", action: close) }
            }
        }
        .padding(.horizontal, 16).padding(.vertical, 10)
        .background(.bar)
    }

    private func note(_ text: String) -> some View { Text(text).font(.footnote).foregroundStyle(.secondary) }
    private func button(_ title: String, action: @escaping () -> Void) -> some View {
        Button(action: action) { Text(title).frame(maxWidth: .infinity) }.buttonStyle(.borderedProminent).controlSize(.large).tint(theme.fill)
    }
}

private struct Character: View {
    let image: CGImage
    @State private var shown: CGImage?

    var body: some View {
        ZStack { if let shown { Image(decorative: shown, scale: 1).resizable().scaledToFit() } }
            .accessibilityElement().accessibilityLabel("このキャラ")
            .task {
                let image = image
                shown = await Task.detached { Drawing.sticker(image, words: "") }.value
            }
    }
}

private struct PieceCell: View {
    let piece: StickerSet.Piece

    var body: some View {
        VStack(spacing: 4) {
            ZStack {
                Color.clear
                if let made = piece.made {
                    Image(made, scale: 1, label: Text(piece.words.isEmpty ? piece.pose : piece.words)).resizable().scaledToFit().opacity(piece.stage == .drawing ? 0.3 : 1)
                }
                if piece.stage == .drawing { ProgressView().accessibilityLabel("描いています") }
                else if piece.made == nil {
                    if piece.stage == .failed { Text(piece.trouble ?? "").font(.footnote).foregroundStyle(.red) } else { Text(piece.pose).font(.subheadline).foregroundStyle(.secondary) }
                }
            }
            .aspectRatio(1, contentMode: .fit)
            if piece.made == nil { Text(piece.words.isEmpty ? "文字なし" : piece.words).bold() } else if let trouble = piece.trouble { Text(trouble).font(.footnote).foregroundStyle(.red) }
        }
        .multilineTextAlignment(.center)
        .padding(10)
        .frame(maxWidth: .infinity)
        .background(Color.received, in: .rect(cornerRadius: 16))
        .contentShape(.rect)
    }
}

private struct PieceEditor: View {
    @Environment(Store.self) private var store
    @Environment(\.dismiss) private var dismiss
    let set: StickerSet, at: Int
    @State private var pose: String
    @State private var words: String

    init(set: StickerSet, at: Int) {
        (self.set, self.at) = (set, at)
        (_pose, _words) = (State(initialValue: set.pieces[at].pose), State(initialValue: set.pieces[at].words))
    }

    private var isDone: Bool { self.set.pieces[at].stage == .done }

    var body: some View {
        NavigationStack {
            Form {
                Section("ポーズや表情") { TextField("ポーズや表情", text: $pose, axis: .vertical).lineLimit(1...4) }
                Section("文字（\(Drawing.mostWords)文字まで）") { TextField("なし", text: $words) }
                if set.isBegun {
                    Section {
                        Button(isDone ? "描き直す（あと\(set.redos)枚）" : "もう一度描く") {
                            save()
                            set.drawAgain(at)
                        }
                        .disabled(!store.maker.canDraw || isDone && set.redos == 0)
                    } footer: { if isDone { Text("ポーズを変えたときは、「描き直す」を押してください。") } }
                }
            }
            .formStyle(.grouped)
            .navigationTitle("ポーズと文字")
            .inlineTitle()
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("キャンセル") { dismiss() } }
                if !set.isBegun || isDone { ToolbarItem(placement: .confirmationAction) { Button(isDone ? "文字を決定" : "決定", action: save) } }
            }
            .onChange(of: pose) { _, now in pose = cut(now, StickerSet.mostPose) }
            .onChange(of: words) { _, now in words = cut(now, Drawing.mostWords) }
        }
        #if os(iOS)
        .presentationDetents([.medium, .large])
        #else
        .frame(minWidth: 360, minHeight: 320)
        #endif
    }

    private func save() {
        set.edit(at, pose: pose, words: words)
        dismiss()
    }

    private func cut(_ text: String, _ most: Int) -> String {
        String(String.UnicodeScalarView(text.unicodeScalars.filter { $0 != "\n" }.prefix(most)))
    }
}

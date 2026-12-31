import SwiftUI

/// Several stickers of one character, drawn together. Each is kept as soon as it is there, so that closing the app loses none of them.
/// Android has the same in StickerSet.kt.
@MainActor @Observable final class StickerSet {
    enum Stage { case waiting, drawing, done, failed }
    /// `pose`: what the AI is told. `image`: without the words. `made`: with them.
    struct Piece: Identifiable {
        let id: Int
        var pose: String, words: String
        var stage = Stage.waiting
        var image: CGImage?, made: CGImage?, kept: OwnSticker?, trouble: String?
    }

    static let mostRedos = 2, mostPose = 100
    /// The painter takes only so many a minute.
    private static let atOnce = 4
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

    let character: CGImage
    private(set) var pieces = ideas.enumerated().map { Piece(id: $0.offset, pose: $0.element.1, words: $0.element.0) }
    private(set) var isBegun = false
    /// How many good ones may still be drawn anew.
    private(set) var redos = mostRedos
    var done: Int { pieces.count { $0.stage == .done } }
    var isBusy: Bool { pieces.contains { $0.stage == .drawing } }
    @ObservationIgnored private var queue: [(at: Int, isRedo: Bool)] = []
    @ObservationIgnored private var jobs: [Int: Task<Void, Never>] = [:]
    @ObservationIgnored private var isStopped = false

    init(of character: CGImage) { self.character = character }

    func stop() {
        isStopped = true
        queue = []
        jobs.values.forEach { $0.cancel() }
    }

    func begin(_ store: Store) {
        guard !isBegun else { return }
        isBegun = true
        for piece in pieces { draw(piece.id, isRedo: false, store) }
    }

    func edit(_ at: Int, pose: String, words: String, _ store: Store) {
        let before = pieces[at]
        guard before.stage != .drawing else { return }
        let (pose, words) = (pose.trimmingCharacters(in: .whitespacesAndNewlines), words.trimmingCharacters(in: .whitespacesAndNewlines))
        if !pose.isEmpty { pieces[at].pose = pose }
        pieces[at].words = words
        if let image = before.image, before.words != words {
            Task { do { try await put(at, image, isNew: false, store) } catch { pieces[at].trouble = error.localizedDescription } }
        }
    }

    func drawAgain(_ at: Int, _ store: Store) {
        let isGood = pieces[at].stage == .done
        guard pieces[at].stage != .drawing, !isGood || redos > 0 else { return }
        if isGood { redos -= 1 }
        draw(at, isRedo: isGood, store)
    }

    private func draw(_ at: Int, isRedo: Bool, _ store: Store) {
        (pieces[at].stage, pieces[at].trouble) = (.drawing, nil)
        queue.append((at, isRedo))
        next(store)
    }

    private func next(_ store: Store) {
        while jobs.count < Self.atOnce, !queue.isEmpty {
            let (at, isRedo) = queue.removeFirst()
            jobs[at] = Task {
                await self.paint(at, isRedo: isRedo, store)
                guard !isStopped else { return }
                jobs[at] = nil
                next(store)
                if !isBusy { await store.maker.look(store) }
            }
        }
    }

    private func paint(_ at: Int, isRedo: Bool, _ store: Store) async {
        do {
            let character = character
            let from = await Task.detached { Drawing.png(character).map(Drawing.model)?.base64EncodedString() }.value
            let png = try await store.draw(StickerMaker.Wish(wish: pieces[at].pose, style: nil, from: from))
            guard let image = await Task.detached(operation: { Drawing.decode(png) }).value else { throw APIError(status: 1, text: "この絵は表示できませんでした。") }
            guard !isStopped else { return }
            try await put(at, image, isNew: true, store)
        } catch {
            guard !isStopped else { return }
            if isRedo { redos += 1 }
            (pieces[at].stage, pieces[at].trouble) = (pieces[at].image == nil ? .failed : .done, error.localizedDescription)
        }
    }

    /// In place of the one before, here and among mine.
    private func put(_ at: Int, _ image: CGImage, isNew: Bool, _ store: Store) async throws {
        let words = pieces[at].words
        let (made, picture, plain) = await Task.detached {
            let made = Drawing.sticker(image, words: words)
            return (made, made.flatMap(Drawing.png), Drawing.png(image))
        }.value
        // Or drawn anew meanwhile. That one gets the words.
        guard !isStopped, isNew || pieces[at].stage != .drawing else { return }
        guard let picture, store.keep(words, picture: picture, plain: plain) else { throw APIError(status: 1, text: "この端末に保存できませんでした。") }
        let old = pieces[at].kept
        (pieces[at].stage, pieces[at].image, pieces[at].made, pieces[at].kept, pieces[at].trouble) = (.done, image, made, store.stickers.first, nil)
        // The same picture has the same id.
        if let old, !pieces.contains(where: { $0.kept?.id == old.id }) { store.drop(old) }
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
        if set.isBusy { return "描いています（\(set.done)/\(set.pieces.count)枚）。数分かかることがあります。アプリを開いたままお待ちください。" }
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
    }

    private var bottom: some View {
        VStack(alignment: .leading, spacing: 8) {
            if !set.isBegun {
                // Where the price goes, once there is one.
                HStack {
                    Text("\(set.pieces.count)枚セット")
                    Spacer()
                    Text("試用中は無料").foregroundStyle(theme.accent)
                }
                .bold()
                note("気に入らない絵は、\(StickerSet.mostRedos)枚まで描き直せます。文字は何度でも変えられます。")
                button("\(set.pieces.count)枚を描く") { set.begin(store) }.disabled(!store.maker.canDraw || left < set.pieces.count)
                if store.maker.about != nil, left < set.pieces.count { note("今日の残りは\(left)枚なので、セットは作れません。明日の朝9時を過ぎると、また作れます。") }
            } else {
                note("描き直しは、あと\(set.redos)枚できます。絵を押してください。")
                if !set.isBusy { button("トークに戻る", action: close) }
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
                            set.drawAgain(at, store)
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
        set.edit(at, pose: pose, words: words, store)
        dismiss()
    }

    private func cut(_ text: String, _ most: Int) -> String {
        String(String.UnicodeScalarView(text.unicodeScalars.filter { $0 != "\n" }.prefix(most)))
    }
}

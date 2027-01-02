import CoreText
import ImageIO
import PhotosUI
import SwiftUI
import UniformTypeIdentifiers

/// Turns what the AI has drawn into a sticker. Android has the same in StickerMaker.kt.
enum Drawing {
    static let side = 512
    /// As in vault/src/stickers.rs.
    private static let largest = 1024
    static let mostWords = 20
    static let mostWish = 300
    /// What the server takes to go by.
    static let mostModel = 700 << 10

    /// Whoever sent it chose these bytes, so only what every app here sends is looked at.
    static func decode(_ png: Data, longest: Int = side) -> CGImage? {
        guard let source = CGImageSourceCreateWithData(png as CFData, nil), CGImageSourceGetType(source) as String? == UTType.png.identifier,
              let about = CGImageSourceCopyPropertiesAtIndex(source, 0, nil) as? [CFString: Any],
              let width = about[kCGImagePropertyPixelWidth] as? Int, let height = about[kCGImagePropertyPixelHeight] as? Int,
              max(width, height) <= largest else { return nil }
        return Picture.decode(source, longest: longest)
    }

    static func png(_ image: CGImage) -> Data? { data(image, .png) }
    static func jpeg(_ image: CGImage) -> Data? { data(image, .jpeg) }
    private static func data(_ image: CGImage, _ type: UTType) -> Data? {
        let out = NSMutableData()
        guard let writer = CGImageDestinationCreateWithData(out, type.identifier as CFString, 1, nil) else { return nil }
        CGImageDestinationAddImage(writer, image, nil)
        return CGImageDestinationFinalize(writer) ? out as Data : nil
    }

    /// Small enough for the server.
    static func model(_ plain: Data) -> Data { plain.count <= mostModel ? plain : decode(plain, longest: 320).flatMap(png) ?? plain }

    private static func canvas(_ width: Int, _ height: Int) -> CGContext? {
        CGColorSpace(name: CGColorSpace.sRGB).flatMap {
            CGContext(data: nil, width: width, height: height, bitsPerComponent: 8, bytesPerRow: width * 4, space: $0, bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)
        }
    }

    /// Only the part where there is anything to see, without what is too faint to see. The AI leaves such dots all
    /// around, and the white edge is drawn so many times over that it would make a white haze of them.
    private static func seen(_ image: CGImage) -> CGImage {
        let (w, h) = (image.width, image.height)
        guard let canvas = canvas(w, h) else { return image }
        canvas.draw(image, in: CGRect(x: 0, y: 0, width: w, height: h))
        guard let bytes = canvas.data?.assumingMemoryBound(to: UInt8.self) else { return image }
        var (left, right, top, bottom) = (w, 0, h, 0)
        for y in 0..<h {
            for x in 0..<w {
                let dot = bytes + (y * w + x) * 4
                guard dot[3] > 16 else { dot.update(repeating: 0, count: 4); continue }
                (left, right) = (min(left, x), max(right, x + 1))
                (top, bottom) = (min(top, y), max(bottom, y + 1))
            }
        }
        guard left < right, let clear = canvas.makeImage() else { return image }
        return clear.cropping(to: CGRect(x: left, y: top, width: right - left, height: bottom - top)) ?? image
    }

    /// The same shape, all white.
    private static func white(_ image: CGImage) -> CGImage? {
        guard let canvas = canvas(image.width, image.height) else { return nil }
        let whole = CGRect(x: 0, y: 0, width: image.width, height: image.height)
        canvas.draw(image, in: whole)
        canvas.setBlendMode(.sourceIn)
        canvas.setFillColor(CGColor(red: 1, green: 1, blue: 1, alpha: 1))
        canvas.fill(whole)
        return canvas.makeImage()
    }

    /// Long ones on two lines, broken where one would take a breath, or in the middle. Android breaks them at the same place.
    static func lines(_ words: String) -> [String] {
        let all = Array(words.trimmingCharacters(in: .whitespacesAndNewlines))
        guard all.count > 10 else { return all.isEmpty ? [] : [String(all)] }
        let middle = (all.count + 1) / 2
        let at = [0, 1, -1, 2, -2, 3, -3].map { middle + $0 }.first { " 　、。！？!?…".contains(all[$0 - 1]) } ?? middle
        return [all[..<at], all[at...]].map { String($0).trimmingCharacters(in: .whitespaces) }
    }

    private static func line(_ text: String, _ size: CGFloat) -> (line: CTLine, width: CGFloat, descent: CGFloat) {
        let font = CTFontCreateWithName("HiraginoSans-W7" as CFString, size, nil)
        let words = NSAttributedString(string: text, attributes: [
            .init(kCTFontAttributeName as String): font, .init(kCTForegroundColorFromContextAttributeName as String): true,
        ])
        let line = CTLineCreateWithAttributedString(words)
        return (line, CTLineGetTypographicBounds(line, nil, nil, nil), CTFontGetDescent(font))
    }

    /// The words stand below the drawing, a little over it. Around everything goes a white edge, so
    /// that it can be seen on any background.
    static func sticker(_ plain: CGImage, words: String) -> CGImage? {
        guard let canvas = canvas(side, side) else { return nil }
        let (side, texts) = (CGFloat(side), lines(words))
        var high: CGFloat = texts.isEmpty ? 0 : 104
        let wide = texts.map { line($0, high).width }.max() ?? 0
        if wide > side - 40 { high *= (side - 40) / wide }

        let block = high * (0.9 + 1.1 * CGFloat(max(texts.count, 1) - 1))

        canvas.interpolationQuality = .high
        let from = seen(plain)
        // Here y goes up.
        let room = CGRect(x: 14, y: 14 + block, width: side - 28, height: side - 28 - block)
        let scale = min(room.width / CGFloat(from.width), room.height / CGFloat(from.height))
        let size = CGSize(width: CGFloat(from.width) * scale, height: CGFloat(from.height) * scale)
        let place = CGRect(origin: CGPoint(x: room.midX - size.width / 2, y: room.minY), size: size)
        if let shape = white(from) {
            for n in 0..<24 {
                let turn = CGFloat(n) * .pi / 12
                canvas.draw(shape, in: place.offsetBy(dx: 8 * cos(turn), dy: 8 * sin(turn)))
            }
        }
        canvas.draw(from, in: place)
        let edge = high * 0.2 + 8
        let drawn = texts.map { line($0, high) }
        // Letters like g reach further down, and their white edge must fit in as well.
        let below = drawn.last.map { -CTLineGetBoundsWithOptions($0.line, .useGlyphPathBounds).minY } ?? 0
        let last = max(14 + min(drawn.last?.descent ?? 0, high * 0.2), below + edge / 2 + 2)
        canvas.setLineJoin(.round)
        canvas.setLineWidth(edge)
        canvas.setStrokeColor(CGColor(red: 1, green: 1, blue: 1, alpha: 1))
        canvas.setFillColor(CGColor(red: 0x5C / 255, green: 0x40 / 255, blue: 0x33 / 255, alpha: 1))
        // The edge of one line must not cover the other.
        for mode in [CGTextDrawingMode.stroke, .fill] {
            canvas.setTextDrawingMode(mode)
            for (n, part) in drawn.enumerated() {
                canvas.textPosition = CGPoint(x: (side - part.width) / 2, y: last + CGFloat(drawn.count - 1 - n) * high * 1.1)
                CTLineDraw(part.line, canvas)
            }
        }
        return canvas.makeImage()
    }
}

/// Turns a wish into the words for the sticker, if it asks for any, and the rest, which is for the AI. Android has the same in StickerMaker.kt.
func wordsIn(_ wish: String) -> (words: String?, rest: String) {
    let all = wish.trimmingCharacters(in: .whitespacesAndNewlines)
    let said = "[「『]([^「」『』]{1,20})[」』]", please = "(?:ください|下さい|ほしい|欲しい)?[、。！!]*"
    func found(_ pattern: String, whole: Bool) -> (range: Range<String.Index>, words: String)? {
        guard let regex = try? Regex(pattern, as: (Substring, Substring).self), let match = whole ? all.wholeMatch(of: regex) : all.firstMatch(of: regex) else { return nil }
        return (match.range, match.output.1.trimmingCharacters(in: .whitespaces))
    }
    if found("((?:文字|言葉|セリフ)[はを]?\\s*(?:なし(?:で|にして)?|消して|取って|外して)\(please))", whole: true) != nil { return ("", "") }
    // 「ねむい」にして
    if let it = found("(?:文字|言葉|セリフ)?[はをに]?\\s*\(said)\\s*(?:[にでと](?:して|変えて|お願い(?:します)?)?)?\(please)", whole: true) { return (it.words, "") }
    // 帽子をかぶせて、「ねむい」って入れて
    guard let it = found("(?:(?:文字|言葉|セリフ)[はをに]?)?\\s*\(said)\\s*(?:と|って|という|の)?\\s*(?:文字|言葉|セリフ)?[もを]?\\s*(?:入れて|いれて|書いて|付けて|つけて)\(please)", whole: false) else { return (nil, all) }
    var rest = all
    rest.removeSubrange(it.range)
    return (it.words, rest.trimmingCharacters(in: CharacterSet(charactersIn: " 　、。\n")))
}

/// A talk with the AI about one sticker. The server draws on when the app is closed, and then rings, as in `StickerSet`.
/// The talk is kept in the vault until a new one begins.
@MainActor @Observable final class StickerMaker {
    enum Style: String, CaseIterable, Identifiable {
        case simple, anime, watercolor, pixel, plush
        var id: Self { self }
        var name: String {
            switch self {
            case .simple: "ゆるい"
            case .anime: "アニメ"
            case .watercolor: "水彩"
            case .pixel: "ドット絵"
            case .plush: "ぬいぐるみ"
            }
        }
    }
    /// `left`: how many more today.
    struct About: Decodable, Sendable { let on: Bool, left: Int }
    /// Made small, and with nothing in it but the picture itself.
    struct Added: Sendable { let jpeg: Data, shown: CGImage }

    /// What came of a wish. `image`: without the words.
    struct Drawn { let image: CGImage; var words: String, isKept = false }
    struct Turn: Identifiable {
        enum What {
            /// From me.
            case said(String, CGImage?)
            case drawn(Drawn)
            /// From the app itself. `kept`: it is one of mine now.
            case told(String, isTrouble: Bool, kept: OwnSticker?)
        }
        let id = UUID()
        var what: What
    }

    /// What is being drawn. `said`: the wish as I wrote it. `words`: to put on it.
    private struct Order: Codable { let asked: StickerSet.Asked, said: String, words: String, isPhoto: Bool; var isSent = false }
    private struct SavedTurn: Codable {
        enum Who: String, Codable { case me, ai, app }
        let who: Who, text: String
        var picture: Data?, flag = false, kept: String?
    }
    private struct Saved: Codable { let turns: [SavedTurn], order: Order?, last: String?, base: String? }
    private static let mostSaved = 30

    private(set) var turns: [Turn] = []
    var wish = ""
    var photo: Added?
    var style: Style?
    /// One of mine whose character is to appear again.
    var base: OwnSticker?
    private(set) var isBusy = false
    /// The server has it, so that the app may be closed.
    var isHandedOver: Bool { order?.isSent == true }
    private(set) var rings = false
    /// While it goes on trying.
    private(set) var trouble: String?
    private(set) var about: About?
    /// The set that is being made of one character.
    private(set) var set: StickerSet?
    /// On screen, so that nobody has to be told.
    @ObservationIgnored var isShown = false
    /// Something came to it since the app began. An old talk does not stand in the way of the stickers.
    @ObservationIgnored private var isNew = false
    var comesFirst: Bool { isBusy || isNew || set?.isBusy == true }
    private var order: Order?
    private var last: String?
    @ObservationIgnored private var job: Task<Void, Never>?
    /// Pictures as they are saved. The same one is often there more than once, and must stay the same.
    @ObservationIgnored private var codes: [ObjectIdentifier: (image: CGImage, data: Data)] = [:]

    /// The one that the next wish changes.
    var current: (id: UUID, drawn: Drawn)? {
        for turn in turns.reversed() { if case .drawn(let drawn) = turn.what { return (turn.id, drawn) } }
        return nil
    }
    var canDraw: Bool { about?.on != false && about?.left != 0 }
    var canAsk: Bool {
        guard !isBusy, photo != nil || !wish.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else { return false }
        if canDraw { return true }
        let (words, rest) = wordsIn(wish)
        return photo == nil && current != nil && words != nil && rest.isEmpty
    }

    /// Whether the talk has asked for this, and not a set.
    func isTalk(_ id: String) -> Bool { id == last }

    func forget() {
        job?.cancel()
        job = nil
        set?.stop()
        set = nil
        (turns, wish, photo, style, base) = ([], "", nil, nil, nil)
        (isBusy, about, order, last) = (false, nil, nil, nil)
        (rings, trouble, isNew, codes) = (false, nil, false, [:])
    }

    func begin(from base: OwnSticker?, _ store: Store) {
        let known = about
        if let order { clear(order.asked.id, store) }
        set?.giveUp()
        forget()
        store.keep(.talk, nil)
        (about, self.base) = (known, base)
    }

    private func clear(_ id: String, _ store: Store) { Task { try? await store.clearSet(id) } }

    func look(_ store: Store) async {
        if let now = try? await store.aboutStickers(), !Task.isCancelled { about = now }
    }

    private func code(_ image: CGImage, isPhoto: Bool = false) -> Data? {
        if let known = codes[ObjectIdentifier(image)] { return known.data }
        guard let data = isPhoto ? Drawing.jpeg(image) : Drawing.png(image) else { return nil }
        know(image, data)
        return data
    }
    private func know(_ image: CGImage, _ data: Data) { codes[ObjectIdentifier(image)] = (image, data) }

    private func save(_ store: Store) {
        let saved = turns.suffix(Self.mostSaved).map { turn -> SavedTurn in
            switch turn.what {
            case .said(let text, let photo): SavedTurn(who: .me, text: text, picture: photo.flatMap { code($0, isPhoto: true) })
            case .drawn(let drawn): SavedTurn(who: .ai, text: drawn.words, picture: code(drawn.image), flag: drawn.isKept)
            case .told(let text, let isTrouble, let kept): SavedTurn(who: .app, text: text, flag: isTrouble, kept: kept?.id)
            }
        }
        guard let text = try? JSONEncoder().encode(Saved(turns: saved, order: order, last: last, base: base?.id)) else { return }
        store.keep(.talk, String(decoding: text, as: UTF8.self))
    }

    private func add(_ what: Turn.What) {
        turns.append(Turn(what: what))
        isNew = true
    }

    func ask(_ store: Store) {
        guard canAsk, store.stickerAiAllowed else { return }
        let asked = wish.trimmingCharacters(in: .whitespacesAndNewlines)
        let (before, added, look) = (current?.drawn, photo, style)
        let (words, rest) = wordsIn(asked)
        let model = added == nil && before == nil ? base.flatMap { store.picture(of: $0, plain: true) } : nil
        add(.said(asked, added?.shown))
        (wish, photo) = ("", nil)
        // Words are put on here, so nobody has to be asked.
        if let words, rest.isEmpty, added == nil, let before {
            add(.drawn(Drawn(image: before.image, words: words)))
            return save(store)
        }
        isBusy = true
        let old = before?.image
        job = Task {
            let from = await Task.detached { added?.jpeg ?? (old.flatMap(Drawing.png) ?? model).map(Drawing.model) }.value
            guard !Task.isCancelled else { return }
            let what = !rest.isEmpty ? rest : !asked.isEmpty ? asked : "この写真をスタンプにして"
            let new = StickerSet.Asked(id: StickerSet.random(16), key: StickerSet.random(32), from: from?.base64EncodedString(), wishes: [what],
                                       style: from == nil || added != nil ? look?.rawValue : nil)
            order = Order(asked: new, said: asked, words: words ?? (added == nil ? before?.words : nil) ?? "", isPhoto: added != nil)
            last = new.id
            // Before it is sent, so that it can be asked for whatever happens.
            save(store)
            Task { await store.askToNotify() }
            await follow(store)
        }
    }

    /// Only while the app is on screen. Otherwise nobody would be rung, because it was fetched already.
    private func follow(_ store: Store) async {
        while let now = order, !Task.isCancelled {
            if !StickerSet.isAway { await step(now, store) }
            if order != nil { try? await Task.sleep(for: .seconds(StickerSet.isAway ? 1 : 2.5)) }
        }
        guard !Task.isCancelled else { return }
        isBusy = false
        if isShown { await Reminders.forgetStickers() } else if let last {
            let isMade = if case .drawn = turns.last?.what { true } else { false }
            Reminders.tell(stickersMade: isMade, order: last)
        }
        await look(store)
    }

    private func step(_ first: Order, _ store: Store) async {
        var now = first
        let id = now.asked.id
        do {
            if !now.isSent {
                try await store.order(now.asked)
                guard !Task.isCancelled else { return }
                now.isSent = true
                order = now
                save(store)
            }
            let far = try await store.progress(of: id)
            guard !Task.isCancelled else { return }
            (rings, trouble) = (far.rings == true, nil)
            switch far.pieces.first {
            case "waiting": return
            case "done":
                let (sealed, key) = (try await store.fetchSticker(0, of: id), now.asked.key)
                let made = await Task.detached { () -> (CGImage, Data)? in
                    guard let image = StickerSet.open(sealed, key).flatMap({ Drawing.decode($0) }), let data = Drawing.png(image) else { return nil }
                    return (image, data)
                }.value
                guard !Task.isCancelled else { return }
                if let made {
                    know(made.0, made.1)
                    add(.drawn(Drawn(image: made.0, words: now.words)))
                    order = nil
                } else { failed(now, "この絵は表示できませんでした。もう一度お試しください。") }
            case "refused": failed(now, "この内容の絵は作れません。言葉を変えてお試しください。")
            default: failed(now, "うまく作れませんでした。もう一度お試しください。")
            }
            save(store)
            clear(id, store)
        } catch {
            guard !Task.isCancelled, !(error is CancellationError) else { return }
            if StickerSet.isPassing(error, isSent: now.isSent) { return trouble = error.localizedDescription }
            failed(now, now.isSent ? StickerSet.lost : error.localizedDescription)
            save(store)
        }
    }

    private func failed(_ now: Order, _ why: String) {
        add(.told(why, isTrouble: true, kept: nil))
        (order, trouble) = (nil, nil)
        // To try again, or in other words.
        guard wish.isEmpty, photo == nil else { return }
        wish = now.said
        if now.isPhoto, let jpeg = now.asked.from.flatMap({ Data(base64Encoded: $0) }), let shown = Photos.decode(jpeg, longest: 400) { photo = Added(jpeg: jpeg, shown: shown) }
    }

    private func change(_ id: UUID, _ work: (inout Drawn) -> Void) {
        guard let at = turns.firstIndex(where: { $0.id == id }), case .drawn(var drawn) = turns[at].what else { return }
        work(&drawn)
        turns[at].what = .drawn(drawn)
    }

    /// One that is still being drawn comes first.
    func openSet(of character: CGImage, _ store: Store) {
        guard set?.isBusy != true, set?.character !== character else { return }
        set?.stop()
        let new = StickerSet(of: character, store)
        new.picture = code(character)
        set = new
    }

    /// What was being made when the app ended.
    func restore(talk: String?, set saved: String?, _ store: Store) {
        if set == nil, let saved {
            set = StickerSet.restore(saved, store)
            set?.follow()
        }
        guard turns.isEmpty, !isBusy, let talk, let old = try? JSONDecoder().decode(Saved.self, from: Data(talk.utf8)) else { return }
        var pictures: [Data: CGImage] = [:]
        if let set, let data = set.picture {
            pictures[data] = set.character
            know(set.character, data)
        }
        func picture(_ data: Data?, isPhoto: Bool) -> CGImage? {
            guard let data else { return nil }
            if let known = pictures[data] { return known }
            guard let image = isPhoto ? Photos.decode(data, longest: 400) : Drawing.decode(data) else { return nil }
            pictures[data] = image
            know(image, data)
            return image
        }
        turns = old.turns.compactMap { turn -> Turn? in
            switch turn.who {
            case .me: Turn(what: .said(turn.text, picture(turn.picture, isPhoto: true)))
            case .ai: picture(turn.picture, isPhoto: false).map { Turn(what: .drawn(Drawn(image: $0, words: turn.text, isKept: turn.flag))) }
            case .app: Turn(what: .told(turn.text, isTrouble: turn.flag, kept: store.stickers.first { $0.id == turn.kept }))
            }
        }
        base = store.stickers.first { $0.id == old.base }
        (last, order) = (old.last, old.order)
        guard order != nil else { return }
        isBusy = true
        job = Task { await follow(store) }
    }

    func set(words: String, _ store: Store) {
        guard let now = current else { return }
        change(now.id) { $0 = Drawn(image: $0.image, words: words.trimmingCharacters(in: .whitespacesAndNewlines)) }
        save(store)
    }

    func goBack(to drawn: Drawn, _ store: Store) {
        add(.told("この絵に戻しました。", isTrouble: false, kept: nil))
        add(.drawn(drawn))
        save(store)
    }

    func keep(_ store: Store) async {
        guard let now = current else { return }
        let (image, words) = (now.drawn.image, now.drawn.words)
        let made = await Task.detached { (Drawing.sticker(image, words: words).flatMap(Drawing.png), Drawing.png(image)) }.value
        guard let picture = made.0, store.keep(words, picture: picture, plain: made.1) else { return }
        change(now.id) { $0.isKept = true }
        add(.told("「自分のスタンプ」に加えました。続けて書くと、同じキャラでもう1枚作れます。", isTrouble: false, kept: store.stickers.first { $0.title == words }))
        save(store)
    }
}

// MARK: On screen

struct StickerMakerPage: View {
    @Environment(Store.self) private var store
    /// `send`: where one can be sent to right away.
    let send: ((OwnSticker) -> Void)?, close: () -> Void
    @State private var leaving = false
    @State private var showsSet = false

    private var maker: StickerMaker { store.maker }

    var body: some View {
        Group {
            if store.stickerAiAllowed {
                MakerTalk(send: send) { showsSet = true }
                    .safeAreaInset(edge: .bottom, spacing: 0) { MakerInput(maker: maker) }
                    .task { await maker.look(store) }
            } else { StickerConsent { store.stickerAiAllowed = true } }
        }
        .navigationTitle("スタンプを作る")
        .inlineTitle()
        .navigationDestination(isPresented: $showsSet) { if let set = maker.set { StickerSetPage(set: set, close: close) } }
        // One that is being drawn shows again.
        .onAppear { if let now = maker.set, now.isBusy || now.isBegun && maker.turns.isEmpty { showsSet = true } }
        .toolbar {
            if !maker.turns.isEmpty {
                ToolbarItem(placement: .primaryAction) {
                    Button("新しく作る") { if maker.isBusy || maker.set?.isBusy == true || maker.current?.drawn.isKept == false && maker.set?.isBegun != true { leaving = true } else { maker.begin(from: nil, store) } }
                }
            }
        }
        .confirmationDialog("新しく作りますか？", isPresented: $leaving, titleVisibility: .visible) {
            Button("新しく作る", role: .destructive) { maker.begin(from: nil, store) }
        } message: { Text("ここまでのやりとりと、まだ加えていない絵は消えます。") }
    }
}

/// Another company than the secretary's, so it is asked separately.
private struct StickerConsent: View {
    let agree: () -> Void

    var body: some View {
        List {
            Section { Text("AI とチャットしながら、自分好みのスタンプを作れます。写真をもとにすることもできます。") }
            Section {
                Label("この画面で AI に書いた文", systemImage: "text.bubble")
                Label("この画面で選んだ写真", systemImage: "photo")
                Label("もとにするスタンプの絵", systemImage: "face.smiling")
            } header: { Text("AI に渡るもの") } footer: { Text("友だちとのトークの内容や、名前は渡しません。写真は、撮影場所などの情報を落としてから渡します。") }
            Section {
                Text("渡したものは、このアプリのサーバーと、AI への中継をする Tachyon を通って、AI を提供する米国の OpenAI 社に届きます。サーバーでは暗号化して預かり、絵をこの端末が受け取ると消します。受け取らなくても7日で消します。Tachyon には残しません。OpenAI 社には原則最長30日残り、AI の学習には使われません。")
                Text("13歳未満の方は使えません。13歳未満の子どもが写った写真も使えません。ほかの人が写った写真は、その人に確かめてから使ってください。")
            }
            Section {
                Button("同意して使う", action: agree).frame(maxWidth: .infinity)
            } footer: { Text("この端末での設定です。あとから「アカウント」でやめられます。") }
        }
    }
}

private struct FromAi: ViewModifier {
    func body(content: Content) -> some View {
        content.padding(.horizontal, 14).padding(.vertical, 10).background(Color.received, in: .rect(cornerRadius: 18))
    }
}

private struct MakerTalk: View {
    @Environment(Store.self) private var store
    @Environment(\.theme) private var theme
    let send: ((OwnSticker) -> Void)?, showSet: () -> Void
    @State private var position = ScrollPosition(edge: .top)

    private var maker: StickerMaker { store.maker }

    var body: some View {
        ScrollView {
            LazyVStack(alignment: .leading, spacing: 10) {
                hello
                ForEach(maker.turns) { row($0) }
                if maker.isBusy {
                    HStack(spacing: 12) {
                        ProgressView()
                        VStack(alignment: .leading) {
                            Text(maker.isHandedOver ? "描いています…" : "サーバーに頼んでいます…")
                            if maker.isHandedOver {
                                Text("1分ほどかかります。" + (maker.rings ? "アプリを閉じて大丈夫です。できたら通知します。" : "アプリを閉じても続けます。あとでまた開いてください。")).font(.footnote).foregroundStyle(.secondary)
                            }
                            if let trouble = maker.trouble { Text(trouble).font(.footnote).foregroundStyle(.red) }
                        }
                    }
                    .modifier(FromAi()).accessibilityElement(children: .combine)
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.horizontal, 16).padding(.vertical, 8)
        }
        .scrollPosition($position)
        .scrollDismissesKeyboard(.interactively)
        .onAppear {
            maker.isShown = true
            if !maker.turns.isEmpty { position.scrollTo(edge: .bottom) }
        }
        .onDisappear { maker.isShown = false }
        .task { await Reminders.forgetStickers() }
        .onChange(of: maker.turns.count) { _, count in withAnimation { position.scrollTo(edge: count == 0 ? .top : .bottom) } }
    }

    @ViewBuilder private func row(_ turn: StickerMaker.Turn) -> some View {
        switch turn.what {
        case .said(let text, let photo):
            VStack(alignment: .trailing, spacing: 4) {
                if let photo {
                    Image(photo, scale: 1, label: Text("選んだ写真")).resizable().scaledToFill().frame(width: 140, height: 140).clipShape(.rect(cornerRadius: 18))
                }
                if !text.isEmpty {
                    Text(text).foregroundStyle(theme.bubbleText).padding(.horizontal, 14).padding(.vertical, 8).background(theme.bubble, in: .rect(cornerRadius: 18))
                }
            }
            .frame(maxWidth: .infinity, alignment: .trailing).padding(.leading, 48)
        case .drawn(let drawn):
            DrawnTurn(drawn: drawn, isCurrent: turn.id == maker.current?.id, showSet: showSet)
        case .told(let text, let isTrouble, let kept):
            VStack(alignment: .leading, spacing: 6) {
                Text(text).foregroundStyle(isTrouble ? AnyShapeStyle(.red) : AnyShapeStyle(.primary)).modifier(FromAi())
                if let kept, let send { Button("このトークに送る", systemImage: "paperplane") { send(kept) }.buttonStyle(.bordered) }
            }
            .padding(.trailing, 48)
        }
    }

    /// How it begins, with what can be chosen before the first picture.
    @ViewBuilder private var hello: some View {
        Text(maker.base == nil ? "どんなスタンプにしますか？ 思いついたまま書いてください。写真を送ってもらえれば、それをもとに描きます。" : "このキャラで、どんなスタンプにしますか？").modifier(FromAi())
        if let base = maker.base { OwnStickerImage(sticker: base).frame(width: 120, height: 120) }
        if maker.turns.isEmpty {
            if maker.base == nil || maker.photo != nil {
                Text("絵の雰囲気").font(.subheadline.bold()).accessibilityAddTraits(.isHeader)
                ScrollView(.horizontal) {
                    HStack(spacing: 8) {
                        look(nil)
                        ForEach(StickerMaker.Style.allCases) { look($0) }
                    }
                    .padding(1)
                }
                .scrollIndicators(.hidden)
            }
            if !store.stickers.isEmpty {
                Text("同じキャラで作る").font(.subheadline.bold()).accessibilityAddTraits(.isHeader)
                ScrollView(.horizontal) {
                    HStack(spacing: 8) {
                        choice(nil)
                        // Further back, they are found with a long press.
                        ForEach(([maker.base].compactMap(\.self) + store.stickers.filter { $0 != maker.base }).prefix(12)) { choice($0) }
                    }
                    .padding(2)
                }
                .scrollIndicators(.hidden)
            }
        }
    }

    private func look(_ style: StickerMaker.Style?) -> some View {
        let isChosen = maker.style == style
        return Button { maker.style = style } label: {
            Text(style?.name ?? "おまかせ").font(.subheadline)
                .foregroundStyle(isChosen ? AnyShapeStyle(.white) : AnyShapeStyle(.primary))
                .padding(.horizontal, 12).frame(minHeight: 36)
                .background(isChosen ? AnyShapeStyle(theme.fill) : AnyShapeStyle(.clear), in: .capsule)
                .overlay { Capsule().strokeBorder(.quaternary, lineWidth: isChosen ? 0 : 1) }
                .contentShape(.capsule)
        }
        .buttonStyle(.plain)
        .accessibilityAddTraits(isChosen ? .isSelected : [])
    }

    private func choice(_ sticker: OwnSticker?) -> some View {
        let isChosen = maker.base == sticker
        return Button { maker.base = sticker } label: {
            Group {
                if let sticker { OwnStickerImage(sticker: sticker).padding(6) } else { Text("新しい\nキャラ").font(.caption).multilineTextAlignment(.center) }
            }
            .frame(width: 72, height: 72)
            .overlay { RoundedRectangle(cornerRadius: 12).strokeBorder(isChosen ? AnyShapeStyle(theme.accent) : AnyShapeStyle(.quaternary), lineWidth: isChosen ? 3 : 1) }
            .contentShape(.rect)
        }
        .buttonStyle(.plain)
        .accessibilityAddTraits(isChosen ? .isSelected : [])
    }
}

private struct DrawnTurn: View {
    @Environment(Store.self) private var store
    @Environment(\.theme) private var theme
    let drawn: StickerMaker.Drawn, isCurrent: Bool, showSet: () -> Void
    @State private var shown: CGImage?
    @State private var keeping = false
    @State private var writing = false
    @State private var words = ""

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            ZStack { if let shown { Image(decorative: shown, scale: 1).resizable().scaledToFit() } }
                .frame(width: isCurrent ? 200 : 120, height: isCurrent ? 200 : 120)
                .modifier(FromAi())
                .accessibilityElement().accessibilityLabel("できたスタンプ" + (drawn.words.isEmpty ? "" : "、\(drawn.words)"))
                .task(id: drawn.words) {
                    let (image, words) = (drawn.image, drawn.words)
                    let made = await Task.detached { Drawing.sticker(image, words: words) }.value
                    if !Task.isCancelled { shown = made }
                }
            VStack(alignment: .leading, spacing: 10) {
                if isCurrent {
                    Button(store.maker.set?.isBusy == true ? "作っているセットを見る" : store.maker.set?.character === drawn.image ? "8枚セットを見る" : "このキャラで8枚セットを作る") {
                        store.maker.openSet(of: drawn.image, store)
                        showSet()
                    }
                    .buttonStyle(.borderedProminent).tint(theme.fill)
                    HStack(spacing: 16) {
                        if !drawn.isKept {
                            Button("この1枚を加える") {
                                keeping = true
                                Task { await store.maker.keep(store); keeping = false }
                            }
                            .disabled(keeping)
                        }
                        Button(drawn.words.isEmpty ? "文字を入れる" : "文字を変える") { (words, writing) = (drawn.words, true) }
                    }
                    .buttonStyle(.borderless)
                } else {
                    Button("この絵に戻す") { store.maker.goBack(to: drawn, store) }.buttonStyle(.borderless)
                }
            }
            .disabled(store.maker.isBusy)
        }
        .padding(.trailing, 48)
        .alert("スタンプの文字", isPresented: $writing) {
            TextField("入れる文字", text: $words)
            Button("決定") { store.maker.set(words: String(String.UnicodeScalarView(words.unicodeScalars.prefix(Drawing.mostWords))), store) }
            Button("キャンセル", role: .cancel) {}
        } message: { Text("\(Drawing.mostWords)文字まで。空にすると消えます。") }
    }
}

private struct MakerInput: View {
    @Environment(Store.self) private var store
    @Environment(\.theme) private var theme
    @Bindable var maker: StickerMaker
    @State private var chosen: PhotosPickerItem?

    private var ideas: [String] {
        maker.current != nil ? ["もっと笑顔にして", "手を振っているところ", "帽子をかぶせて", "もっとシンプルに"] : ["ふとんで丸まる、眠そうな柴犬", "コーヒーを飲むペンギン", "旗を振って応援するうさぎ"]
    }
    private var note: String? {
        maker.about.map { !$0.on ? "このサーバーでは、まだ使えません。" : $0.left == 0 ? "今日はもう作れません。明日の朝9時を過ぎると、また作れます。" : "今日はあと\($0.left)枚作れます。" }
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            if !maker.isBusy, maker.wish.isEmpty, maker.photo == nil, maker.canDraw, maker.base == nil || maker.current != nil {
                ScrollView(.horizontal) {
                    HStack(spacing: 8) { ForEach(ideas, id: \.self) { idea in Button(idea) { maker.wish = idea }.font(.subheadline).buttonStyle(.bordered).buttonBorderShape(.capsule) } }
                        .padding(.horizontal, 16)
                }
                .scrollIndicators(.hidden)
            }
            if let photo = maker.photo {
                HStack(spacing: 10) {
                    Image(photo.shown, scale: 1, label: Text("選んだ写真")).resizable().scaledToFill().frame(width: 56, height: 56).clipShape(.rect(cornerRadius: 12))
                    Text("送ると、OpenAI 社の AI に届きます。13歳未満の子どもが写った写真は使えません。").font(.footnote).foregroundStyle(.secondary)
                    Spacer(minLength: 0)
                    Button("写真を外す", systemImage: "xmark") { maker.photo = nil }
                        .labelStyle(.iconOnly).buttonStyle(.plain).foregroundStyle(.secondary).frame(width: 44, height: 44).contentShape(.rect)
                }
                .padding(.horizontal, 16)
            }
            HStack(alignment: .bottom, spacing: 8) {
                PhotosPicker(selection: $chosen, matching: .images) { Label("写真を選ぶ", systemImage: "photo") }
                    .labelStyle(.iconOnly).font(.title3).buttonStyle(.plain).frame(width: 42, height: 42).contentShape(.rect)
                    .disabled(maker.isBusy || !maker.canDraw)
                HStack(alignment: .bottom, spacing: 4) {
                    TextField(maker.current == nil ? "どんなスタンプ？" : "直したいところや、次の1枚", text: $maker.wish, axis: .vertical)
                        .textFieldStyle(.plain).lineLimit(1...5).padding(.leading, 16).padding(.vertical, 10)
                        #if os(macOS)
                        .onSubmit { maker.ask(store) }
                        #endif
                    Button("送信", systemImage: "arrow.up.circle.fill") { maker.ask(store) }
                        .labelStyle(.iconOnly).font(.title).buttonStyle(.plain)
                        .symbolRenderingMode(.palette).foregroundStyle(.white, theme.fill)
                        .frame(width: 44, height: 42).opacity(maker.canAsk ? 1 : 0).disabled(!maker.canAsk)
                }
                .background(.background, in: .rect(cornerRadius: 21))
                .overlay { RoundedRectangle(cornerRadius: 21).stroke(.quaternary) }
            }
            .padding(.horizontal, 12)
            if let note { Text(note).font(.footnote).foregroundStyle(.secondary).padding(.horizontal, 20) }
        }
        .padding(.vertical, 8)
        .background(.bar)
        .onChange(of: maker.wish) { _, now in
            if now.unicodeScalars.count > Drawing.mostWish { maker.wish = String(String.UnicodeScalarView(now.unicodeScalars.prefix(Drawing.mostWish))) }
        }
        .onChange(of: chosen) { _, item in
            guard let item else { return }
            chosen = nil
            Task {
                let data = try? await item.loadTransferable(type: Data.self)
                let made = await Task.detached { () -> StickerMaker.Added? in
                    guard let data, let picture = Picture(data, longest: 1024, most: Drawing.mostModel), let shown = Photos.decode(picture.jpeg, longest: 400) else { return nil }
                    return StickerMaker.Added(jpeg: picture.jpeg, shown: shown)
                }.value
                if let made { maker.photo = made } else { store.error = "写真を読み込めませんでした。" }
            }
        }
    }
}

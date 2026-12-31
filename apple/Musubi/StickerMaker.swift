import CoreText
import ImageIO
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
    private static let mostModel = 700 << 10

    /// Whoever sent it chose these bytes, so only what every app here sends is looked at.
    static func decode(_ png: Data, longest: Int = side) -> CGImage? {
        guard let source = CGImageSourceCreateWithData(png as CFData, nil), CGImageSourceGetType(source) as String? == UTType.png.identifier,
              let about = CGImageSourceCopyPropertiesAtIndex(source, 0, nil) as? [CFString: Any],
              let width = about[kCGImagePropertyPixelWidth] as? Int, let height = about[kCGImagePropertyPixelHeight] as? Int,
              max(width, height) <= largest else { return nil }
        return Picture.decode(source, longest: longest)
    }

    static func png(_ image: CGImage) -> Data? {
        let out = NSMutableData()
        guard let writer = CGImageDestinationCreateWithData(out, UTType.png.identifier as CFString, 1, nil) else { return nil }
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

    /// Only the part where there is anything to see.
    private static func seen(_ image: CGImage) -> CGImage {
        let (w, h) = (image.width, image.height)
        guard let canvas = canvas(w, h) else { return image }
        canvas.draw(image, in: CGRect(x: 0, y: 0, width: w, height: h))
        guard let bytes = canvas.data?.assumingMemoryBound(to: UInt8.self) else { return image }
        var (left, right, top, bottom) = (w, 0, h, 0)
        for y in 0..<h {
            for x in 0..<w where bytes[(y * w + x) * 4 + 3] > 16 {
                (left, right) = (min(left, x), max(right, x + 1))
                (top, bottom) = (min(top, y), max(bottom, y + 1))
            }
        }
        guard left < right else { return image }
        return image.cropping(to: CGRect(x: left, y: top, width: right - left, height: bottom - top)) ?? image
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

/// One sticker on its way from a wish to my own ones. Lives as long as the app, so that closing the page loses nothing.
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
    struct Wish: Encodable, Sendable { let wish: String, style: String?, from: String? }

    var wish = ""
    var words = ""
    var style: Style?
    /// One of mine whose character is to appear again.
    var base: OwnSticker?
    /// What came of it, without words.
    private(set) var drawn: CGImage?
    private(set) var isBusy = false
    private(set) var problem: String?
    private(set) var about: About?
    @ObservationIgnored private var job: Task<Void, Never>?

    func forget() {
        job?.cancel()
        job = nil
        (wish, words, style, base, drawn) = ("", "", nil, nil, nil)
        (isBusy, problem, about) = (false, nil, nil)
    }

    func begin(from base: OwnSticker?) {
        let known = about
        forget()
        (about, self.base) = (known, base)
    }

    func look(_ store: Store) async {
        if let now = try? await store.aboutStickers(), !Task.isCancelled { about = now }
    }

    /// Anew, or with the picture that is there and what is to change about it.
    func draw(_ store: Store) {
        let asked = wish.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !isBusy, !asked.isEmpty, store.stickerAiAllowed else { return }
        (isBusy, problem) = (true, nil)
        let (before, model, look) = (drawn, base.flatMap { store.picture(of: $0, plain: true) }, style)
        job = Task {
            do {
                let from = await Task.detached { (before.flatMap(Drawing.png) ?? model).map(Drawing.model) }.value
                let png = try await store.draw(Wish(wish: asked, style: from == nil ? look?.rawValue : nil, from: from?.base64EncodedString()))
                guard let image = await Task.detached(operation: { Drawing.decode(png) }).value else { throw APIError(status: 1, text: "この絵は表示できませんでした。もう一度お試しください。") }
                guard !Task.isCancelled else { return }
                // From here on it says what to change.
                (drawn, wish) = (image, "")
            } catch {
                guard !Task.isCancelled, !(error is CancellationError) else { return }
                problem = error.localizedDescription
            }
            isBusy = false
            await self.look(store)
        }
    }

    func keep(_ store: Store) async -> Bool {
        guard let drawn else { return false }
        let text = words.trimmingCharacters(in: .whitespacesAndNewlines)
        let made = await Task.detached { (Drawing.sticker(drawn, words: text).flatMap(Drawing.png), Drawing.png(drawn)) }.value
        guard let picture = made.0, store.keep(text, picture: picture, plain: made.1) else { return false }
        begin(from: nil)
        return true
    }
}

// MARK: On screen

struct StickerMakerPage: View {
    @Environment(Store.self) private var store
    let done: () -> Void

    var body: some View {
        Group {
            if store.stickerAiAllowed { Maker(maker: store.maker, done: done) } else { StickerConsent { store.stickerAiAllowed = true } }
        }
        .navigationTitle("スタンプを作る")
        .inlineTitle()
    }
}

/// Another company than the secretary's, so it is asked separately.
private struct StickerConsent: View {
    let agree: () -> Void

    var body: some View {
        List {
            Section { Text("どんな絵がいいかを言葉で書くと、AI がスタンプにします。") }
            Section {
                Label("どんな絵にするかを書いた文", systemImage: "text.bubble")
                Label("もとにする絵（選んだときだけ）", systemImage: "photo")
            } header: { Text("AI に渡るもの") } footer: { Text("トークの内容、あなたや友だちの名前、スタンプに入れる文字は渡しません。") }
            Section {
                Text("渡したものは、このアプリのサーバーを通って、AI を提供する米国の OpenAI 社に届きます。サーバーには残しません。OpenAI 社には原則最長30日残り、AI の学習には使われません。")
                Text("13歳未満の方は使えません。")
            }
            Section {
                Button("同意して使う", action: agree).frame(maxWidth: .infinity)
            } footer: { Text("この端末での設定です。あとから「アカウント」でやめられます。") }
        }
    }
}

private struct Maker: View {
    @Environment(Store.self) private var store
    @Environment(\.theme) private var theme
    @Bindable var maker: StickerMaker
    let done: () -> Void
    @State private var preview: CGImage?
    @State private var keeping = false

    private var canAsk: Bool {
        !maker.isBusy && !maker.wish.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty && maker.about?.on != false && maker.about?.left != 0
    }

    var body: some View {
        Form { if maker.drawn == nil { new } else { change } }
            .formStyle(.grouped)
            .task { await maker.look(store) }
            .onChange(of: maker.words) { _, now in
                if now.unicodeScalars.count > Drawing.mostWords { maker.words = String(String.UnicodeScalarView(now.unicodeScalars.prefix(Drawing.mostWords))) }
            }
            .onChange(of: maker.wish) { _, now in
                if now.unicodeScalars.count > Drawing.mostWish { maker.wish = String(String.UnicodeScalarView(now.unicodeScalars.prefix(Drawing.mostWish))) }
            }
    }

    private func wish(_ title: String, _ example: String) -> some View {
        TextField(title, text: $maker.wish, prompt: Text(example), axis: .vertical).lineLimit(2...5).labelsHidden().disabled(maker.isBusy)
    }

    @ViewBuilder private var left: some View {
        if let about = maker.about {
            Text(!about.on ? "このサーバーでは、まだ使えません。" : about.left == 0 ? "今日はもう作れません。明日の朝9時を過ぎると、また作れます。" : "今日はあと\(about.left)枚作れます。")
        }
    }

    private var busy: some View {
        HStack(spacing: 12) {
            ProgressView()
            VStack(alignment: .leading) {
                Text("描いています…")
                Text("1分ほどかかることがあります。閉じても続きます。").font(.footnote).foregroundStyle(.secondary)
            }
        }
        .accessibilityElement(children: .combine)
    }

    @ViewBuilder private var new: some View {
        Section("どんな絵？") {
            wish("どんな絵？", maker.base == nil ? "例：ふとんで丸まる、眠そうな柴犬" : "例：手を振って、ありがとうと言っている")
        }
        if !store.stickers.isEmpty {
            Section("同じキャラで作る") {
                ScrollView(.horizontal) {
                    HStack(spacing: 8) {
                        choice(nil)
                        // Further back, they are found with a long press.
                        ForEach(([maker.base].compactMap(\.self) + store.stickers.filter { $0 != maker.base }).prefix(12)) { choice($0) }
                    }
                    .padding(2)
                }
                .scrollIndicators(.hidden)
                .disabled(maker.isBusy)
            }
        }
        if maker.base == nil {
            Section {
                Picker("絵の雰囲気", selection: $maker.style) {
                    Text("おまかせ").tag(StickerMaker.Style?.none)
                    ForEach(StickerMaker.Style.allCases) { Text($0.name).tag(Optional($0)) }
                }
                .disabled(maker.isBusy)
            }
        }
        Section {
            if maker.isBusy { busy } else { Button("作る") { maker.draw(store) }.frame(maxWidth: .infinity).disabled(!canAsk) }
        } footer: {
            VStack(alignment: .leading, spacing: 6) { Problem(text: maker.problem); left }
        }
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

    private struct Shown: Equatable { let drawn: CGImage?, words: String }

    @ViewBuilder private var change: some View {
        Section {
            ZStack {
                if let preview { Image(decorative: preview, scale: 1).resizable().scaledToFit().opacity(maker.isBusy ? 0.3 : 1) }
                if maker.isBusy { busy }
            }
            .frame(maxWidth: .infinity).frame(height: 200)
            .accessibilityElement(children: maker.isBusy ? .contain : .ignore).accessibilityLabel(maker.isBusy ? "" : "できたスタンプ")
            .task(id: Shown(drawn: maker.drawn, words: maker.words)) {
                guard let drawn = maker.drawn else { return }
                let words = maker.words
                let made = await Task.detached { Drawing.sticker(drawn, words: words) }.value
                if !Task.isCancelled { preview = made }
            }
            TextField("入れる文字（なくても可）", text: $maker.words)
            Button("自分のスタンプに加える") {
                keeping = true
                Task {
                    let isKept = await maker.keep(store)
                    keeping = false
                    if isKept { done() }
                }
            }
            .frame(maxWidth: .infinity).disabled(maker.isBusy || keeping)
        }
        Section {
            wish("直したいところ", "例：もっと笑顔に、帽子をかぶせて")
            Button("この絵を直す") { maker.draw(store) }.frame(maxWidth: .infinity).disabled(!canAsk)
        } header: { Text("直したいところ") } footer: {
            VStack(alignment: .leading, spacing: 6) { Problem(text: maker.problem); left }
        }
        Section { Button("最初から作る") { maker.begin(from: nil) }.frame(maxWidth: .infinity).disabled(maker.isBusy) }
    }
}

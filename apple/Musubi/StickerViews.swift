import SwiftUI

struct StickerImage: View {
    @Environment(\.theme) private var theme
    let id: String
    @ScaledMetric(relativeTo: .body) private var side = 150.0

    var body: some View {
        if Sticker.known(id) != nil {
            Image("Stickers/\(id)").resizable().scaledToFit().frame(width: min(side, 220), height: min(side, 220))
        } else {
            Text("新しいスタンプです。アプリを更新すると見られます。")
                .font(.footnote).foregroundStyle(theme.cardQuiet)
                .padding(.horizontal, 14).padding(.vertical, 8)
                .background(.received, in: .rect(cornerRadius: 18))
        }
    }
}

struct StickerBubble: View {
    @Environment(Store.self) private var store
    let message: Message, id: String, mine: Bool

    var body: some View {
        StickerImage(id: id)
            .contentShape(.rect)
            .accessibilityElement()
            .accessibilityLabel("\(mine ? "自分" : store.user(message.senderId).name)、\(Sticker.words(id))")
            .accessibilityValue(message.date.clock)
    }
}

struct DrawnBubble: View {
    @Environment(\.theme) private var theme
    @Environment(Store.self) private var store
    let message: Message, drawn: Message.Drawn, mine: Bool
    @ScaledMetric(relativeTo: .body) private var side = 150.0
    @State private var image: CGImage?
    @State private var problem = false
    @State private var tries = 0

    var body: some View {
        ZStack {
            if let image {
                Image(decorative: image, scale: 1).resizable().scaledToFit()
            } else if problem {
                Button { tries += 1 } label: { Label("もう一度読み込む", systemImage: "arrow.clockwise").font(.footnote).padding(8) }
                    .buttonStyle(.plain).foregroundStyle(theme.cardInk).background(.received, in: .rect(cornerRadius: 18))
            } else { ProgressView() }
        }
        .frame(width: min(side, 220), height: min(side, 220))
        .contentShape(.rect)
        .accessibilityElement(children: problem ? .contain : .ignore)
        .accessibilityLabel("\(mine ? "自分" : store.user(message.senderId).name)、\(message.stickerWords)")
        .accessibilityValue(message.date.clock)
        .task(id: "\(drawn.picture.file):\(tries)") {
            guard image == nil else { return }
            problem = false
            do { image = try await Photos.sticker(drawn.picture, room: message.roomId, token: store.token) } catch { problem = !Task.isCancelled }
        }
        // It may have failed only for want of a connection.
        .onChange(of: store.online) { if store.online, problem { tries += 1 } }
    }
}

struct OwnStickerImage: View {
    @Environment(Store.self) private var store
    let sticker: OwnSticker
    @State private var image: CGImage?

    var body: some View {
        ZStack {
            Color.clear
            if let image { Image(decorative: image, scale: 1).resizable().scaledToFit() }
        }
        .aspectRatio(1, contentMode: .fit)
        .accessibilityElement().accessibilityLabel(sticker.title.isEmpty ? "文字のないスタンプ" : sticker.title)
        .task(id: sticker.id) {
            guard let png = store.picture(of: sticker) else { return }
            image = await Task.detached { Drawing.decode(png, longest: 256) }.value
        }
    }
}

/// All stickers, and the way to new ones. One tap sends one.
struct StickerPicker: View {
    @Environment(Store.self) private var store
    @Environment(\.dismiss) private var dismiss
    @Environment(\.theme) private var theme
    let room: String
    @State private var making = false
    @State private var dropping: OwnSticker?
    #if os(iOS)
    @State private var height = PresentationDetent.medium
    #endif

    var body: some View {
        NavigationStack {
            ScrollView {
                LazyVGrid(columns: [GridItem(.adaptive(minimum: 76), spacing: 8)], alignment: .leading, spacing: 8) {
                    Section {
                        Button { making = true } label: {
                            VStack(spacing: 4) {
                                Image(systemName: "plus").font(.title3)
                                Text("AI で作る").font(.caption)
                            }
                            .foregroundStyle(theme.accent)
                            .frame(maxWidth: .infinity, maxHeight: .infinity).aspectRatio(1, contentMode: .fit)
                            .background(.quaternary, in: .rect(cornerRadius: 12))
                        }
                        .buttonStyle(.plain)
                        ForEach(store.stickers) { sticker in
                            Button { store.send(sticker, to: room); dismiss() } label: { OwnStickerImage(sticker: sticker).contentShape(.rect) }
                                .buttonStyle(.plain).accessibilityHint("送信します")
                                .contextMenu {
                                    Button("同じキャラで作る", systemImage: "sparkles") { store.maker.begin(from: sticker, store); making = true }
                                    Button("削除", systemImage: "trash", role: .destructive) { dropping = sticker }
                                }
                        }
                    } header: { name("自分のスタンプ") }
                    Section {
                        ForEach(Sticker.all) { sticker in
                            Button { store.send(sticker, to: room); dismiss() } label: {
                                Image("Stickers/\(sticker.id)").resizable().scaledToFit().contentShape(.rect)
                            }
                            .buttonStyle(.plain)
                            .accessibilityLabel(sticker.title).accessibilityHint("送信します")
                        }
                    } header: { name("ねこ") }
                }
                .padding()
            }
            .navigationTitle("スタンプ")
            .inlineTitle()
            .toolbar { ToolbarItem(placement: .cancellationAction) { Button("閉じる") { dismiss() } } }
            .navigationDestination(isPresented: $making) { StickerMakerPage(send: { store.send($0, to: room); dismiss() }, close: { dismiss() }) }
            .confirmationDialog("このスタンプを削除しますか？", isPresented: .init(get: { dropping != nil }, set: { if !$0 { dropping = nil } }), titleVisibility: .visible, presenting: dropping) { sticker in
                Button("削除", role: .destructive) { store.drop(sticker) }
            } message: { _ in Text("自分のスタンプから消えます。送ったものは、トークに残ります。") }
        }
        // One that is being made shows again.
        .onAppear { if store.maker.comesFirst { making = true } }
        #if os(iOS)
        .onChange(of: making) { if making { height = .large } }
        .presentationDetents([.medium, .large], selection: $height)
        #else
        .frame(minWidth: 420, minHeight: 440)
        #endif
    }

    private func name(_ text: String) -> some View {
        Text(text).font(.headline).frame(maxWidth: .infinity, alignment: .leading).padding(.top, 4).accessibilityAddTraits(.isHeader)
    }
}

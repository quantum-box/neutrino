import SwiftUI

struct StickerImage: View {
    let id: String
    @ScaledMetric(relativeTo: .body) private var side = 150.0

    var body: some View {
        if Sticker.known(id) != nil {
            Image("Stickers/\(id)").resizable().scaledToFit().frame(width: min(side, 220), height: min(side, 220))
        } else {
            Text("新しいスタンプです。アプリを更新すると見られます。")
                .font(.footnote).foregroundStyle(.secondary)
                .padding(.horizontal, 14).padding(.vertical, 8)
                .background(Color.received, in: .rect(cornerRadius: 18))
        }
    }
}

struct StickerBubble: View {
    @Environment(Store.self) private var store
    let message: Message, id: String, mine: Bool

    var body: some View {
        StickerImage(id: id)
            .contentShape(.rect)
            .contextMenu { Section(message.date.clock + (message.again ? "・あとから届きました" : "")) {} }
            .accessibilityElement()
            .accessibilityLabel("\(mine ? "自分" : store.user(message.senderId).name)、\(Sticker.words(id))")
            .accessibilityValue(message.date.clock)
    }
}

/// One tap sends it.
struct StickerPicker: View {
    @Environment(\.dismiss) private var dismiss
    let send: (Sticker) -> Void

    var body: some View {
        NavigationStack {
            ScrollView {
                LazyVGrid(columns: [GridItem(.adaptive(minimum: 76), spacing: 8)], spacing: 8) {
                    ForEach(Sticker.all) { sticker in
                        Button { send(sticker); dismiss() } label: {
                            Image("Stickers/\(sticker.id)").resizable().scaledToFit().contentShape(.rect)
                        }
                        .buttonStyle(.plain)
                        .accessibilityLabel(sticker.title).accessibilityHint("送信します")
                    }
                }
                .padding()
            }
            .navigationTitle("スタンプ")
            .inlineTitle()
            .toolbar { ToolbarItem(placement: .cancellationAction) { Button("閉じる") { dismiss() } } }
        }
        #if os(iOS)
        .presentationDetents([.medium, .large])
        #else
        .frame(minWidth: 420, minHeight: 440)
        #endif
    }
}

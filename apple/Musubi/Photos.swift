import ImageIO
import SwiftUI
import UniformTypeIdentifiers

/// A photo made ready to be sent: small enough, and with nothing in it but the picture itself.
struct Picture: Sendable {
    let jpeg: Data, width: Int, height: Int

    static let longestSide = 2048
    /// As in vault/src/photos.rs.
    static let mostBytes = (4 << 20) - (64 << 10) - 4

    /// Where and when it was taken, and with what, stays behind: only the pixels are taken over.
    init?(_ data: Data, longest: Int = Self.longestSide, most: Int = Self.mostBytes) {
        guard let source = CGImageSourceCreateWithData(data as CFData, nil), let small = Self.decode(source, longest: longest),
              let space = CGColorSpace(name: CGColorSpace.sRGB),
              let canvas = CGContext(data: nil, width: small.width, height: small.height, bitsPerComponent: 8, bytesPerRow: 0, space: space, bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue)
        else { return nil }
        // White behind a picture that can be seen through.
        let whole = CGRect(x: 0, y: 0, width: small.width, height: small.height)
        canvas.setFillColor(CGColor(red: 1, green: 1, blue: 1, alpha: 1))
        canvas.fill(whole)
        canvas.draw(small, in: whole)
        guard let image = canvas.makeImage() else { return nil }
        for quality in [0.8, 0.6, 0.4, 0.2] {
            let out = NSMutableData()
            guard let writer = CGImageDestinationCreateWithData(out, UTType.jpeg.identifier as CFString, 1, nil) else { return nil }
            CGImageDestinationAddImage(writer, image, [kCGImageDestinationLossyCompressionQuality: quality] as CFDictionary)
            guard CGImageDestinationFinalize(writer) else { return nil }
            if out.length <= most {
                (jpeg, width, height) = (out as Data, image.width, image.height)
                return
            }
        }
        return nil
    }

    /// One that this app has made itself.
    init?(sticker png: Data) {
        guard let image = Drawing.decode(png) else { return nil }
        (jpeg, width, height) = (png, image.width, image.height)
    }

    /// Never larger in memory than asked for, whatever the file says about itself.
    static func decode(_ source: CGImageSource, longest: Int) -> CGImage? {
        CGImageSourceCreateThumbnailAtIndex(source, 0, [
            kCGImageSourceCreateThumbnailFromImageAlways: true, kCGImageSourceCreateThumbnailWithTransform: true,
            kCGImageSourceShouldCacheImmediately: true, kCGImageSourceThumbnailMaxPixelSize: longest,
        ] as CFDictionary)
    }
}

/// A photo on its way out. Only in memory: one that is not out when the app ends has to be chosen again.
struct SendingPhoto: Identifiable, Sendable {
    let id = UUID().uuidString
    let roomId: String, picture: Picture
    /// Of a sticker.
    var title: String?
    /// Sealed once, so that trying again does not leave a second file at the server.
    var sealed: Vault.Sealed?
    var isAtServer = false
    /// The ids under which its message was tried.
    var tries: [String] = []
    /// Waits for me to decide.
    var held = false
}

/// Photos from the server. They stay sealed on this device too, in a folder that the system may empty.
enum Photos {
    private static let folder = URL.cachesDirectory.appending(path: "photos")
    private final class Shown { let image: CGImage; init(_ image: CGImage) { self.image = image } }
    /// The system empties it when memory runs short.
    nonisolated(unsafe) private static let shown: NSCache<NSString, Shown> = {
        let cache = NSCache<NSString, Shown>()
        cache.totalCostLimit = 64 << 20
        return cache
    }()

    static func jpeg(_ photo: Photo, room: String, token: String?) async throws -> Data {
        // The vault let only plain names through.
        let file = folder.appending(path: photo.file)
        if let kept = await Task.detached(operation: { (try? Data(contentsOf: file)).flatMap { try? Vault.open(photo, $0) } }).value { return kept }
        let sealed = try await API.fetch("/v1/mls/rooms/\(room)/files/\(photo.file)", token: token)
        return try await Task.detached {
            let jpeg = try Vault.open(photo, sealed)
            keep(sealed, as: photo.file)
            return jpeg
        }.value
    }

    static func keep(_ sealed: Data, as name: String) {
        try? FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        try? sealed.write(to: folder.appending(path: name), options: .atomic)
    }

    static func image(_ photo: Photo, room: String, token: String?, longest: Int) async throws -> CGImage {
        let key = "\(photo.file):\(longest)" as NSString
        if let known = shown.object(forKey: key) { return known.image }
        let jpeg = try await jpeg(photo, room: room, token: token)
        guard let image = await Task.detached(operation: { decode(jpeg, longest: longest) }).value else { throw APIError(status: 1, text: "この写真は表示できません。") }
        shown.setObject(Shown(image), forKey: key, cost: image.bytesPerRow * image.height)
        return image
    }

    static func sticker(_ picture: Photo, room: String, token: String?) async throws -> CGImage {
        let key = picture.file as NSString
        if let known = shown.object(forKey: key) { return known.image }
        let png = try await jpeg(picture, room: room, token: token)
        guard let image = await Task.detached(operation: { Drawing.decode(png) }).value else { throw APIError(status: 1, text: "このスタンプは表示できません。") }
        shown.setObject(Shown(image), forKey: key, cost: image.bytesPerRow * image.height)
        return image
    }

    /// Whoever sent it chose these bytes, so only what every app here sends is looked at.
    static func decode(_ jpeg: Data, longest: Int) -> CGImage? {
        guard let source = CGImageSourceCreateWithData(jpeg as CFData, nil), CGImageSourceGetType(source) as String? == UTType.jpeg.identifier else { return nil }
        return Picture.decode(source, longest: longest)
    }

    static func forget() {
        shown.removeAllObjects()
        try? FileManager.default.removeItem(at: folder)
    }
}

// MARK: On screen

/// How large a photo is in a chat. Very long ones are cut there, and whole when opened.
private func size(_ width: Int, _ height: Int) -> CGSize {
    let shape = min(max(CGFloat(width) / CGFloat(max(height, 1)), 0.5), 2)
    return shape > 1 ? CGSize(width: 260, height: 260 / shape) : CGSize(width: 260 * shape, height: 260)
}

struct PhotoBubble: View {
    @Environment(Store.self) private var store
    let message: Message, photo: Photo, mine: Bool
    let open: () -> Void

    @State private var image: CGImage?
    @State private var problem = false
    @State private var tries = 0

    var body: some View {
        Button { if problem { tries += 1 } else { open() } } label: {
            ZStack {
                Rectangle().fill(.received)
                if let image {
                    Image(decorative: image, scale: 1).resizable().scaledToFill()
                } else if problem {
                    Label("もう一度読み込む", systemImage: "arrow.clockwise").font(.footnote).padding(8)
                } else { ProgressView() }
            }
            .frame(width: size(photo.w, photo.h).width, height: size(photo.w, photo.h).height)
            .clipShape(.rect(cornerRadius: 18)).contentShape(.rect(cornerRadius: 18))
        }
        .buttonStyle(.plain)
        #if os(iOS)
        .contentShape(.contextMenuPreview, .rect(cornerRadius: 18))
        #endif
        .accessibilityLabel("\(mine ? "自分" : store.user(message.senderId).name)、写真\(problem ? "、読み込めませんでした" : "")")
        .accessibilityValue(message.date.clock)
        .task(id: "\(photo.file):\(tries)") { await load() }
        // It may have failed only for want of a connection.
        .onChange(of: store.online) { if store.online, problem { tries += 1 } }
    }

    private func load() async {
        guard image == nil else { return }
        problem = false
        do { image = try await Photos.image(photo, room: message.roomId, token: store.token, longest: 800) } catch { problem = !Task.isCancelled }
    }
}

/// Mine, not out yet.
struct SendingPhotoBubble: View {
    @Environment(\.theme) private var theme
    @Environment(Store.self) private var store
    let item: SendingPhoto
    @State private var image: CGImage?
    private var isSticker: Bool { item.title != nil }
    private var place: CGSize { isSticker ? CGSize(width: 150, height: 150) : size(item.picture.width, item.picture.height) }

    var body: some View {
        VStack(alignment: .trailing, spacing: 4) {
            ZStack {
                if !isSticker { Rectangle().fill(.received) }
                if let image { Image(decorative: image, scale: 1).resizable().scaledToFill().opacity(0.6) }
                if !item.held { ProgressView() }
            }
            .frame(width: place.width, height: place.height)
            .clipShape(.rect(cornerRadius: isSticker ? 0 : 18))
            .accessibilityElement().accessibilityLabel((isSticker ? "スタンプ" : "写真") + (item.held ? "" : "を送信しています"))
            if item.held {
                Menu {
                    Button("もう一度送信", systemImage: "arrow.clockwise") { store.retry(item) }
                    Button("削除", systemImage: "trash", role: .destructive) { store.discard(item) }
                } label: {
                    Label("未送信", systemImage: "exclamationmark.circle.fill").font(.footnote).foregroundStyle(theme.sky?.ink ?? .red).frame(minHeight: 32)
                }
                .buttonStyle(.plain).fixedSize()
            }
        }
        .frame(maxWidth: .infinity, alignment: .trailing)
        .padding(.leading, 48).padding(.top, 2)
        .task {
            let (jpeg, isSticker) = (item.picture.jpeg, isSticker)
            image = await Task.detached { isSticker ? Drawing.decode(jpeg) : Photos.decode(jpeg, longest: 800) }.value
        }
    }
}

private struct SharedPhoto: Transferable {
    let jpeg: Data
    static var transferRepresentation: some TransferRepresentation {
        DataRepresentation(exportedContentType: .jpeg) { $0.jpeg }.suggestedFileName("写真.jpg")
    }
}

/// One photo on the whole screen.
struct PhotoPage: View {
    @Environment(Store.self) private var store
    @Environment(\.dismiss) private var dismiss
    let message: Message, photo: Photo

    @State private var found: (image: CGImage, jpeg: Data)?
    @State private var problem: String?
    @State private var zoom = 1.0
    @State private var place = CGSize.zero
    @GestureState private var pinch = 1.0
    @GestureState private var pull = CGSize.zero

    var body: some View {
        NavigationStack {
            GeometryReader { space in
                ZStack {
                    Color.black
                    if let found {
                        Image(decorative: found.image, scale: 1).resizable().scaledToFit()
                            .scaleEffect(max(1, zoom * pinch))
                            .offset(x: place.width + pull.width, y: place.height + pull.height)
                            .accessibilityElement().accessibilityLabel("\(store.user(message.senderId).name)からの写真")
                    } else if let problem {
                        Text(problem).foregroundStyle(.white).padding()
                    } else { ProgressView().tint(.white) }
                }
                .frame(width: space.size.width, height: space.size.height).clipped().contentShape(.rect)
                .gesture(MagnifyGesture().updating($pinch) { value, pinch, _ in pinch = value.magnification }.onEnded { value in
                    zoom = min(max(1, zoom * value.magnification), 6)
                    place = held(place, in: space.size)
                })
                .simultaneousGesture(DragGesture().updating($pull) { value, pull, _ in if zoom > 1 { pull = value.translation } }.onEnded { value in
                    guard zoom > 1 else { return }
                    place = held(CGSize(width: place.width + value.translation.width, height: place.height + value.translation.height), in: space.size)
                })
                .onTapGesture(count: 2) { withAnimation { (zoom, place) = (zoom > 1 ? 1 : 2.5, .zero) } }
            }
            .ignoresSafeArea(edges: .bottom)
            .background(.black)
            .navigationTitle("\(message.date.day) \(message.date.clock)")
            .inlineTitle()
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("閉じる") { dismiss() } }
                ToolbarItem(placement: .primaryAction) {
                    if let found {
                        ShareLink(item: SharedPhoto(jpeg: found.jpeg), preview: SharePreview("写真", image: Image(decorative: found.image, scale: 1))) { Label("共有・保存", systemImage: "square.and.arrow.up") }
                    }
                }
            }
        }
        // The bar lies on black, whatever the device is set to.
        .toolbarColorScheme(.dark, for: .automatic)
        .environment(\.colorScheme, .dark)
        .tint(.white)
        #if os(macOS)
        .frame(minWidth: 640, minHeight: 520)
        #endif
        .task {
            do {
                let jpeg = try await Photos.jpeg(photo, room: message.roomId, token: store.token)
                guard let image = await Task.detached(operation: { Photos.decode(jpeg, longest: Picture.longestSide) }).value else { throw APIError(status: 1, text: "この写真は表示できません。") }
                found = (image, jpeg)
            } catch { if !Task.isCancelled { problem = (error as? APIError)?.text ?? "この写真は表示できません。" } }
        }
    }

    /// Not so far that the photo is lost from sight.
    private func held(_ place: CGSize, in space: CGSize) -> CGSize {
        let (x, y) = (space.width * (zoom - 1) / 2, space.height * (zoom - 1) / 2)
        return CGSize(width: min(max(place.width, -x), x), height: min(max(place.height, -y), y))
    }
}

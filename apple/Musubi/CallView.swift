import SwiftUI
@preconcurrency import WebRTC

/// Beside the menu of a chat.
struct CallButtons: View {
    @Environment(Store.self) private var store
    let room: Room
    var body: some View {
        if Calls.isPossible(in: room, store) {
            Button("音声通話をかける", systemImage: "phone") { Task { await Calls.shared.place(room, video: false, store) } }
            Button("ビデオ通話をかける", systemImage: "video") { Task { await Calls.shared.place(room, video: true, store) } }
        }
    }
}

/// A call in the chat. Tapping it offers to call back.
struct CallBubble: View {
    @Environment(\.theme) private var theme
    let message: Message
    let call: CallLine
    let room: Room
    let mine: Bool

    private var symbol: String { call.isMissed(mine: mine) ? "phone.arrow.down.left" : call.video ? "video.fill" : "phone.fill" }

    var body: some View {
        Menu { CallButtons(room: room) } label: {
            Label { Text(call.text(mine: mine)).foregroundStyle(mine ? theme.bubbleText : theme.cardInk) } icon: {
                Image(systemName: symbol).foregroundStyle(call.isMissed(mine: mine) ? .red : mine ? theme.bubbleText : theme.cardInk)
            }
            .padding(.horizontal, 14).padding(.vertical, 10)
            .background(mine ? theme.bubble : theme.received, in: .rect(cornerRadius: 18))
        }
        .buttonStyle(.plain).menuIndicator(.hidden).fixedSize(horizontal: false, vertical: true)
        .accessibilityLabel("\(call.text(mine: mine))、\(message.date.clock)")
    }
}

/// The app with what a call needs around it. Made small, the call is a line at the top.
struct WithCalls: ViewModifier {
    @Environment(Store.self) private var store
    @Environment(\.scenePhase) private var phase
    #if os(macOS)
    @Environment(\.openWindow) private var openWindow
    @Environment(\.dismissWindow) private var dismissWindow
    #endif
    private let calls = Calls.shared

    func body(content: Content) -> some View {
        // Not as an inset: that would cover the buttons at the top.
        VStack(spacing: 0) {
            if let now = calls.now, calls.isSmall {
                Button { calls.isSmall = false } label: {
                    HStack {
                        Image(systemName: "phone.fill")
                        Text("\(store.callName(now.room))　\(now.state)").monospacedDigit().lineLimit(1)
                        Spacer()
                        Text("戻る")
                    }
                    .foregroundStyle(.white).padding(.horizontal, 16).frame(minHeight: 44).contentShape(.rect)
                }
                .buttonStyle(.plain).background(Color(red: 0.12, green: 0.49, blue: 0.24))
                .accessibilityHint("通話の画面に戻る")
            }
            content
        }
        #if os(iOS)
        .onChange(of: phase, initial: true) { calls.isVisible = phase != .background }
        #else
        .onChange(of: calls.isShown) { _, shown in
            if shown { openWindow(id: "call"); NSApplication.shared.requestUserAttention(.criticalRequest) } else { dismissWindow(id: "call") }
        }
        #endif
    }
}

extension Store {
    func callName(_ id: String) -> String { room(id)?.name(for: me?.id ?? "") ?? "" }
}

private extension Calls.Shown {
    var state: String {
        switch phase {
        case .calling: reached ? "呼び出し中…" : "発信中…"
        case .ringing: video ? "ビデオ通話の着信" : "音声通話の着信"
        case .linking: "接続中…"
        case .talking: lost ? "つなぎ直しています…" : secs.asTime
        }
    }
}

private extension Calls.Ended {
    var text: String {
        switch how {
        case .answered: "通話が終わりました　\(secs.asTime)"
        case .lost: "接続が切れました　\(secs.asTime)"
        case .elsewhere: "ほかの端末で応答しました"
        case .failed: "つながりませんでした"
        case .busy: "相手は通話中です"
        case .cancelled: "通話をやめました"
        case .declined: outgoing ? "応答がありませんでした" : "通話に出ませんでした"
        case .missed: outgoing ? "応答がありませんでした" : "不在着信"
        }
    }
}

/// The call itself, in front of everything else.
struct CallView: View {
    private let calls = Calls.shared

    var body: some View {
        ZStack {
            Color(red: 0.09, green: 0.09, blue: 0.11).ignoresSafeArea()
            if let now = calls.now { screen(now) } else if let ended = calls.view.ended {
                VStack(spacing: 12) {
                    Text(name(ended.room)).font(.title)
                    Text(ended.text)
                }
                .multilineTextAlignment(.center).padding(32)
                .onAppear { AccessibilityNotification.Announcement(ended.text).post() }
            }
        }
        .foregroundStyle(.white)
        .environment(\.locale, Locale(identifier: "ja_JP"))
        #if os(macOS)
        // Closed by hand, the call goes on.
        .onDisappear { if calls.now?.phase == .ringing { calls.hang() } else if calls.now != nil { calls.isSmall = true } }
        #endif
    }

    private func colorKey(_ room: String) -> String? { calls.store.flatMap { store in store.room(room).map { Tone.key($0, me: store.me?.id ?? "") } } }
    private func name(_ room: String) -> String { calls.store?.callName(room) ?? "" }

    @ViewBuilder private func screen(_ now: Calls.Shown) -> some View {
        let theirs = now.phase == .talking && now.theirCamera ? calls.link?.theirs : nil
        let mine = now.camera ? calls.link?.mine : nil
        if let theirs { CallPicture(track: theirs, fills: false).id(ObjectIdentifier(theirs)).ignoresSafeArea().accessibilityLabel("相手の映像") }
        VStack(spacing: 10) {
            if theirs == nil { Avatar(name: name(now.room), id: colorKey(now.room)).scaleEffect(2).padding(.vertical, 40).padding(.top, 32) }
            Text(name(now.room)).font(theirs == nil ? .title : .headline).lineLimit(2).accessibilityAddTraits(.isHeader)
            Text(now.state).monospacedDigit().opacity(0.85)
            if now.phase == .talking, now.theirMute { Text("相手はマイクを切っています").font(.callout).opacity(0.85) }
            Spacer()
            HStack(alignment: .top, spacing: 10) {
                if now.phase == .ringing {
                    button("出ない", "phone.down.fill", .red) { calls.hang() }
                    Spacer().frame(maxWidth: 80)
                    button("出る", now.video ? "video.fill" : "phone.fill", .green) { Task { await calls.accept() } }
                } else {
                    button(now.muted ? "マイク オフ" : "マイク", now.muted ? "mic.slash.fill" : "mic.fill", isOn: now.muted) { calls.mute(!now.muted) }
                    #if os(iOS)
                    button("スピーカー", "speaker.wave.2.fill", isOn: calls.sound.isSpeaker) { calls.sound.choose(speaker: !calls.sound.isSpeaker) }
                    #endif
                    button(now.camera ? "カメラ" : "カメラ オフ", now.camera ? "video.fill" : "video.slash.fill", isOn: now.camera) { Task { await calls.camera(!now.camera) } }
                    #if os(iOS)
                    if now.camera { button("切り替え", "arrow.triangle.2.circlepath.camera.fill") { calls.link?.turnCamera() } }
                    #endif
                    button("終わる", "phone.down.fill", .red) { calls.hang() }
                }
            }
        }
        .multilineTextAlignment(.center).padding(.horizontal, 12).padding(.bottom, 24).padding(.top, 12).frame(maxWidth: .infinity)
        .overlay(alignment: .topTrailing) {
            if let mine {
                CallPicture(track: mine, fills: true, isMirrored: calls.link?.isFront == true).id(ObjectIdentifier(mine))
                    .frame(width: 104, height: 156).clipShape(.rect(cornerRadius: 12)).padding(12).accessibilityLabel("自分の映像")
            }
        }
        #if os(iOS)
        .overlay(alignment: .topLeading) {
            if now.phase != .ringing {
                Button("通話の画面を小さくする", systemImage: "chevron.down") { calls.isSmall = true }
                    .labelStyle(.iconOnly).font(.title3).frame(width: 48, height: 48).contentShape(.rect)
            }
        }
        #endif
    }

    private func button(_ name: String, _ symbol: String, _ color: Color? = nil, isOn: Bool = false, act: @escaping () -> Void) -> some View {
        Button(action: act) {
            VStack(spacing: 6) {
                Image(systemName: symbol).font(.title2).foregroundStyle(isOn && color == nil ? .black : .white)
                    .frame(width: 60, height: 60).background(color ?? (isOn ? .white : .white.opacity(0.22)), in: .circle)
                Text(name).font(.caption).lineLimit(2)
            }
            .frame(maxWidth: 66)
        }
        .buttonStyle(.plain).dynamicTypeSize(...DynamicTypeSize.xLarge)
    }
}

#if os(iOS)
/// A window of its own, because a sheet or a photo may be open in the other one.
@MainActor enum CallWindow {
    private static var window: UIWindow?

    static func show(_ yes: Bool) {
        guard yes else {
            window?.isHidden = true
            window = nil
            return
        }
        guard window == nil else { return }
        let scenes = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }
        guard let scene = scenes.first(where: { $0.activationState == .foregroundActive }) ?? scenes.first else { return }
        // The keyboard would stay in front.
        scene.keyWindow?.endEditing(true)
        let new = UIWindow(windowScene: scene)
        new.windowLevel = .normal + 1
        new.rootViewController = UIHostingController(rootView: CallView())
        new.isHidden = false
        window = new
    }
}

private struct CallPicture: UIViewRepresentable {
    let track: RTCVideoTrack
    let fills: Bool
    var isMirrored = false

    func makeUIView(context: Context) -> RTCMTLVideoView {
        let view = RTCMTLVideoView()
        view.videoContentMode = fills ? .scaleAspectFill : .scaleAspectFit
        track.add(view)
        return view
    }
    func updateUIView(_ view: RTCMTLVideoView, context: Context) { view.transform = isMirrored ? .init(scaleX: -1, y: 1) : .identity }
    func makeCoordinator() -> RTCVideoTrack { track }
    static func dismantleUIView(_ view: RTCMTLVideoView, coordinator: RTCVideoTrack) { coordinator.remove(view) }
}
#else
private struct CallPicture: NSViewRepresentable {
    let track: RTCVideoTrack
    let fills: Bool
    var isMirrored = false

    /// The view of WebRTC would stretch the picture.
    final class Frame: NSView, @preconcurrency RTCVideoViewDelegate {
        let inner = RTCMTLNSVideoView()
        let fills: Bool
        private var size = CGSize(width: 16, height: 9)
        init(fills: Bool) {
            self.fills = fills
            super.init(frame: .zero)
            clipsToBounds = true
            inner.delegate = self
            addSubview(inner)
        }
        required init?(coder: NSCoder) { nil }
        func videoView(_: any RTCVideoRenderer, didChangeVideoSize new: CGSize) {
            guard new.width > 0, new.height > 0 else { return }
            size = new
            needsLayout = true
        }
        override func layout() {
            super.layout()
            let (w, h) = (bounds.width / size.width, bounds.height / size.height)
            let scale = fills ? max(w, h) : min(w, h)
            let own = CGSize(width: size.width * scale, height: size.height * scale)
            inner.frame = CGRect(x: (bounds.width - own.width) / 2, y: (bounds.height - own.height) / 2, width: own.width, height: own.height)
        }
    }

    func makeNSView(context: Context) -> Frame {
        let view = Frame(fills: fills)
        track.add(view.inner)
        return view
    }
    func updateNSView(_ view: Frame, context: Context) {}
    func makeCoordinator() -> RTCVideoTrack { track }
    static func dismantleNSView(_ view: Frame, coordinator: RTCVideoTrack) { coordinator.remove(view.inner) }
}
#endif

import AVFoundation
import SwiftUI

/// The call of this device. The library decides who rings and when it is over, the same as on
/// Android: see calls.rs. This does what it says.
@MainActor @Observable
final class Calls {
    static let shared = Calls()

    enum Phase: String, Decodable { case calling, ringing, linking, talking }
    struct Shown: Decodable, Equatable {
        let call: String, room: String, video: Bool, outgoing: Bool, phase: Phase
        /// It rings at the other end.
        let reached: Bool
        let secs: Int
        /// The connection is gone for the moment.
        let lost: Bool
        let camera: Bool, muted: Bool, theirCamera: Bool, theirMute: Bool
    }
    struct Ended: Decodable, Equatable { let call: String, room: String, outgoing: Bool, video: Bool, how: CallLine.How, secs: Int }
    struct View: Decodable { var now: Shown?, ended: Ended?, busy = false }
    /// Where to ask how this device can be reached from outside, and who passes a call on if nothing else works.
    struct Server: Decodable, Sendable { let urls: [String], username: String?, credential: String? }

    struct Event: Encodable {
        struct Candidate: Encodable { let candidate: String, mid: String?, line: Int32 }
        var `is`: String
        var room: String?, video: Bool?, call: String?, ok: Bool?, calls: [Talk.Open]?, on: Bool?, bytes: String?
        var turn: Int?, sdp: String?, candidate: Candidate?, up: Bool?
    }
    private struct Act: Decodable {
        let `do`: String
        let room: String?, call: String?, text: String?, id: String?, bytes: String?, turn: Int?, sdp: String?, candidate: String?, mid: String?, line: Int32?
    }
    private struct Answer: Decodable { let acts: [Act], view: View }

    private(set) var view = View()
    var now: Shown? { view.now }
    /// The person looks at something else in the app meanwhile.
    var isSmall = false { didSet { if isSmall != oldValue { show() } } }
    private(set) var link: CallLink?
    let sound = CallSound()

    @ObservationIgnored private(set) weak var store: Store?
    @ObservationIgnored private var ticking: Task<Void, Never>?
    @ObservationIgnored private var servers: Task<[Server], Never>?
    /// Whether they want to be seen, also while another app is in front and the camera is off.
    @ObservationIgnored private var wantsCamera = false
    /// The app is on screen.
    @ObservationIgnored var isVisible = true { didSet { if isVisible != oldValue { follow() } } }

    // MARK: What the person does

    /// Only between two people who are friends, and not while something about them is in question.
    static func isPossible(in room: Room, _ store: Store) -> Bool {
        guard room.kind == "direct", room.isEarlier != true, store.stop(in: room) == nil, let other = room.members.first(where: { $0.id != store.me?.id }) else { return false }
        return !other.isBot && store.friends.contains { $0.id == other.id }
    }

    /// The microphone is asked for first: a call without it would be of no use.
    func place(_ room: Room, video: Bool, _ store: Store) async {
        self.store = store
        guard now == nil else { return isSmall = false }
        guard store.online else { return store.error = "サーバーにつながりません。通信状況を確認してください。" }
        guard await mayTalk(video: video), now == nil else { return }
        askServers()
        isSmall = false
        tell(Event(is: "place", room: room.id, video: video))
    }

    func accept() async {
        guard let ringing = now, ringing.phase == .ringing, await mayTalk(video: ringing.video), now?.call == ringing.call else { return }
        askServers()
        tell(Event(is: "accept"))
    }

    private func mayTalk(video: Bool) async -> Bool {
        guard await AVCaptureDevice.requestAccess(for: .audio) else {
            store?.error = "通話には、マイクの許可が必要です。設定アプリで、このアプリにマイクを許可してください。"
            return false
        }
        wantsCamera = video ? await AVCaptureDevice.requestAccess(for: .video) : false
        return true
    }

    /// Declines, gives up or ends.
    func hang() { if now != nil { tell(Event(is: "hang")) } }
    func mute(_ yes: Bool) { tell(Event(is: "mute", on: yes)) }
    func camera(_ yes: Bool) async {
        if yes, await !AVCaptureDevice.requestAccess(for: .video) {
            store?.error = "カメラを使うには、設定アプリで、このアプリにカメラを許可してください。"
            return
        }
        wantsCamera = yes
        if yes { sound.preferSpeaker() }
        follow()
    }

    // MARK: What comes from outside

    /// After every look at the chats: the calls that others have begun there.
    func look(_ open: [Talk.Open], _ store: Store) {
        self.store = store
        tell(Event(is: "open", calls: open))
    }
    func heard(_ call: String, _ bytes: String) { tell(Event(is: "heard", call: call, bytes: bytes)) }

    /// Signed out, or this account cannot be read any more.
    func reset() { tell(Event(is: "reset")) }

    // MARK: What the library makes of it

    func tell(_ event: Event) {
        guard let answer: Answer = try? Vault.call(event) else { return }
        let before = view
        view = answer.view
        for act in answer.acts { perform(act) }
        if let now, now.call != before.now?.call, !now.outgoing { (isSmall, wantsCamera) = (false, false) }
        if view.busy, ticking == nil {
            ticking = Task { [weak self] in
                while let self, self.view.busy {
                    try? await Task.sleep(for: .milliseconds(250))
                    self.tell(Event(is: "tick"))
                }
                self?.ticking = nil
            }
        }
        follow()
        if (now == nil) != (before.now == nil) || (view.ended == nil) != (before.ended == nil) || now?.call != before.now?.call { show() }
    }

    /// Keeps microphone, camera and loudspeaker at what is agreed on.
    private func follow() {
        guard let now else { return sound.end() }
        let camera = wantsCamera && isVisible
        if now.phase != .ringing, now.camera != camera { return tell(Event(is: "camera", on: camera)) }
        if now.phase == .ringing { sound.leave() }
        link?.use(microphone: !now.muted, camera: now.camera)
        sound.play(now.phase == .ringing ? .ring : now.phase == .calling && now.reached ? .waiting : nil)
        sound.isNear(now.phase != .ringing && !now.camera && !now.theirCamera && !sound.isSpeaker)
        #if os(iOS)
        UIApplication.shared.isIdleTimerDisabled = now.camera || now.theirCamera && now.phase == .talking
        #endif
    }

    private func show() {
        #if os(iOS)
        if view.now == nil && view.ended == nil { UIApplication.shared.isIdleTimerDisabled = false }
        CallWindow.show(isShown)
        #endif
    }
    var isShown: Bool { (now != nil || view.ended != nil) && !isSmall }

    private func askServers() {
        struct Answer: Decodable, Sendable { let servers: [Server] }
        let token = store?.token
        servers = Task { (try? await API.call("GET", "/v1/calls/servers", token: token, as: Answer.self))?.servers ?? [] }
    }

    private func perform(_ act: Act) {
        guard let store else { return }
        // Also said while signing out, when the store has none any more a moment later.
        let token = store.token
        let (call, room, text) = (act.call ?? "", act.room ?? "", act.text ?? "")
        switch act.do {
        case "invite":
            sound.begin(video: now?.video == true)
            Task {
                var ok = true
                do { try await store.sayCall("call", UUID().uuidString, text, in: room) } catch {
                    ok = false
                    store.error = error.localizedDescription
                }
                tell(Event(is: "placed", call: call, ok: ok))
            }
        case "record":
            Task {
                // Without it, the chat goes on saying that somebody is calling.
                for wait in [1, 2, 4, 8, 15, 30, 60, 0] {
                    guard store.token == token else { return }
                    do { return try await store.sayCall("call_end", act.id ?? "", text, in: room) } catch is CancellationError { return } catch {}
                    try? await Task.sleep(for: .seconds(wait))
                }
            }
        case "signal":
            Task { _ = try? await API.call("POST", "/v1/mls/rooms/\(room)/signals", token: token, body: ["call": call, "bytes": act.bytes ?? ""], as: Empty.self) }
        case "start":
            link?.close()
            sound.begin(video: now?.video == true)
            link = CallLink(call, servers) { [weak self] in self?.tell($0) }
        case "stop":
            link?.close()
            link = nil
        case "offer": link?.offer(act.turn ?? 0)
        case "answer": link?.answer(act.turn ?? 0, act.sdp ?? "")
        case "take": link?.take(act.turn ?? 0, act.sdp ?? "")
        case "candidate": link?.add(act.candidate ?? "", act.mid, act.line ?? 0)
        default: break
        }
    }
}

/// Where a call is heard, and what it sounds like before anybody talks.
@MainActor @Observable
final class CallSound {
    enum Tone { case ring, waiting }
    private(set) var isSpeaker = false
    @ObservationIgnored private var isOn = false
    /// They have chosen by hand.
    @ObservationIgnored private var isChosen = false
    @ObservationIgnored private var tone: Tone?
    @ObservationIgnored private var player: AVAudioPlayer?
    @ObservationIgnored private var shaking: Task<Void, Never>?
    @ObservationIgnored private var changes: Task<Void, Never>?

    func begin(video: Bool) {
        guard !isOn else { return }
        (isOn, isChosen) = (true, false)
        #if os(iOS)
        CallLink.takeSound(video: video)
        look()
        changes = Task { [weak self] in
            for await _ in NotificationCenter.default.notifications(named: AVAudioSession.routeChangeNotification).map({ _ in }) { self?.look() }
        }
        #endif
    }

    func end() {
        play(nil)
        isNear(false)
        leave()
    }

    /// The call is not mine to hear yet, or any more.
    func leave() {
        guard isOn else { return }
        isOn = false
        changes?.cancel()
        #if os(iOS)
        CallLink.leaveSound()
        #endif
    }

    #if os(iOS)
    private func look() { isSpeaker = AVAudioSession.sharedInstance().currentRoute.outputs.contains { $0.portType == .builtInSpeaker } }
    #endif

    func choose(speaker: Bool) {
        isChosen = true
        #if os(iOS)
        CallLink.speaker(speaker)
        look()
        #endif
    }

    /// Whoever shows themselves holds the phone away from the ear.
    func preferSpeaker() {
        #if os(iOS)
        let isWorn = AVAudioSession.sharedInstance().currentRoute.outputs.contains { ![.builtInReceiver, .builtInSpeaker].contains($0.portType) }
        if !isChosen, !isWorn { choose(speaker: true); isChosen = false }
        #endif
    }

    /// Dark and deaf to touch while it is held to the ear.
    func isNear(_ yes: Bool) {
        #if os(iOS)
        if UIDevice.current.isProximityMonitoringEnabled != yes { UIDevice.current.isProximityMonitoringEnabled = yes }
        #endif
    }

    func play(_ new: Tone?) {
        guard new != tone else { return }
        tone = new
        player?.stop()
        player = nil
        shaking?.cancel()
        shaking = nil
        guard let new else { return }
        #if os(iOS)
        // Quiet while the phone is set to silent.
        if new == .ring { try? AVAudioSession.sharedInstance().setCategory(.soloAmbient) }
        #endif
        player = try? AVAudioPlayer(data: new == .ring ? Self.ring : Self.waiting)
        player?.numberOfLoops = -1
        player?.play()
        #if os(iOS)
        if new == .ring {
            shaking = Task {
                while !Task.isCancelled {
                    AudioServicesPlaySystemSound(kSystemSoundID_Vibrate)
                    try? await Task.sleep(for: .seconds(2))
                }
            }
        }
        #endif
    }

    // Made here, so that no sound file of anybody else is needed. The second one is what phones in Japan sound like.
    private static let ring = wave([(0.18, 784), (0.18, 988), (0.36, 1175), (0.2, 0), (0.18, 784), (0.18, 988), (0.36, 1175), (1.4, 0)], trembling: 0, volume: 0.5)
    private static let waiting = wave([(1, 400), (2, 0)], trembling: 16, volume: 0.2)

    private static func wave(_ notes: [(seconds: Double, pitch: Double)], trembling: Double, volume: Double) -> Data {
        let rate = 16_000.0
        var samples: [Int16] = []
        for note in notes {
            let count = Int(note.seconds * rate)
            for i in 0..<count {
                let t = Double(i) / rate
                // Without a click at either end.
                let edge = min(1, Double(min(i, count - i)) / (0.01 * rate))
                let tremble = trembling == 0 ? 1 : 0.6 + 0.4 * sin(2 * .pi * trembling * t)
                samples.append(note.pitch == 0 ? 0 : Int16(sin(2 * .pi * note.pitch * t) * edge * tremble * volume * 32_000))
            }
        }
        func bytes(_ value: some FixedWidthInteger) -> Data { withUnsafeBytes(of: value.littleEndian) { Data($0) } }
        let size = UInt32(samples.count * 2)
        var out = Data("RIFF".utf8) + bytes(36 + size) + Data("WAVEfmt ".utf8) + bytes(UInt32(16)) + bytes(UInt16(1)) + bytes(UInt16(1))
        out += bytes(UInt32(rate)) + bytes(UInt32(rate * 2)) + bytes(UInt16(2)) + bytes(UInt16(16)) + Data("data".utf8) + bytes(size)
        for sample in samples { out += bytes(sample) }
        return out
    }
}

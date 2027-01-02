#if os(iOS)
import AVFoundation
import CallKit
@preconcurrency import PushKit
import UIKit
import UserNotifications
@preconcurrency import WebRTC

/// Calls that come in, as the system shows them: also while the app is closed or the phone is locked.
///
/// Apple wakes a closed app for a call only if it lets the phone ring at once. The server's word is
/// all there is at that moment. So the phone rings, the app connects, and the library finds out
/// whether somebody calls. If nobody does, it is over again.
@MainActor
final class PhoneCalls: NSObject {
    static let shared = PhoneCalls()

    private struct Ring {
        let call: String, room: String, id: UUID
        /// As it came, so that the notice of a missed call goes away like any other.
        var sealed: String?, n: Int64?
        /// Since when the server alone says that it rings. Nothing once the library knows of it.
        var expected: Date?
        /// They have answered, but the devices do not look for each other yet.
        var answer: CXAnswerCallAction?
    }
    /// The one call that the system shows.
    private var ring: Ring? { didSet { Calls.shared.keepConnected() } }
    /// Calls that the system rings or has rung for. The app shows them only once they were answered.
    private var rung: Set<String> = []
    /// Nobody wants to be disturbed now, so these make no sound here either.
    private var quiet: [String: Ring] = [:]
    private var declined: Set<String> = []
    private var over: Set<String> = []
    private var patience: Task<Void, Never>?
    private var registry: PKPushRegistry?
    private let control = CXCallController()
    private let provider: CXProvider
    /// Where Apple reaches this phone for calls. Another one than for messages.
    private(set) var token: String?

    private override init() {
        let how = CXProviderConfiguration()
        (how.supportsVideo, how.maximumCallGroups, how.maximumCallsPerCallGroup) = (true, 1, 1)
        how.supportedHandleTypes = [.generic]
        // That list goes to iCloud. Who talks with whom stays in the chats.
        how.includesCallsInRecents = false
        provider = CXProvider(configuration: how)
        super.init()
        provider.setDelegate(self, queue: nil)
    }

    /// At every start, because the system may have started the app for a call.
    func begin() {
        #if !targetEnvironment(simulator)
        registry = PKPushRegistry(queue: .main)
        registry?.delegate = self
        registry?.desiredPushTypes = [.voIP]
        #endif
    }

    /// The system rings for it, or has answered it: then it also says when there is sound.
    func has(_ call: String) -> Bool { ring?.call == call }
    /// It was never answered here, so the system has shown all there was to see.
    func hides(_ call: String) -> Bool { rung.contains(call) }
    func isQuiet(_ call: String) -> Bool { quiet[call] != nil }
    /// The app has yet to find out about a call.
    var isWaiting: Bool { ring?.expected != nil || patience != nil }

    // MARK: What comes from Apple

    private func came(_ sealed: String?, _ done: @escaping () -> Void) {
        nonisolated(unsafe) let done = done
        if UIApplication.shared.applicationState == .background { Calls.shared.isVisible = false }
        let note = sealed.flatMap { Note.open(["m": $0]) }
        guard let note, note.kind == .call, let call = note.call, let id = Self.id(call) else { return pretend(UUID(), nil, done) }
        if ring?.call == call {
            ring?.sealed = sealed
            ring?.n = note.n
            // Known already. The system says so, and that is enough for Apple.
            return provider.reportNewIncomingCall(with: id, update: update(note.room, video: false)) { @Sendable _ in done() }
        }
        let store = Store.ifPossible()
        guard let store, store.token != nil, !store.waiting, ring == nil, Calls.shared.now == nil, !over.contains(call) else { return pretend(id, note.room, done) }
        rung.insert(call)
        ring = Ring(call: call, room: note.room, id: id, sealed: sealed, n: note.n, expected: .now)
        wait(for: call)
        report(id, update(note.room, video: false), done) { [self] outcome in
            guard ring?.call == call, outcome != .shown else { return }
            // The library still finds out about it, and then it is a missed call.
            if outcome == .quiet { quiet[call] = ring }
            rung.remove(call)
            if ring?.expected == nil { ring = nil; Calls.shared.renew() }
        }
    }

    /// Something has to ring, or Apple sends nothing any more.
    private func pretend(_ id: UUID, _ room: String?, _ done: @escaping () -> Void) {
        report(id, update(room, video: false), done) { [self] _ in provider.reportCall(with: id, endedAt: nil, reason: .unanswered) }
    }

    /// Without a word from the library for so long, there is no connection, or no call.
    private func wait(for call: String) {
        patience?.cancel()
        patience = Task {
            try? await Task.sleep(for: .seconds(20))
            guard !Task.isCancelled else { return }
            giveUp(call)
        }
    }

    /// Everything that the server had at `time` is here.
    func caughtUp(asOf time: Date) {
        if let ring, let since = ring.expected, since < time { giveUp(ring.call) }
    }

    /// Nothing came of it.
    private func giveUp(_ call: String) {
        patience?.cancel()
        patience = nil
        guard let ring, ring.call == call, ring.expected != nil else { return Calls.shared.keepConnected() }
        ring.answer?.fail()
        end(ring, .unanswered)
        let room = Store.current?.room(ring.room), last = room?.lastMessage.flatMap { $0.seq == ring.n ? $0.call : nil }
        // Settled on another device before this one looked.
        if let how = last?.how, how == .answered || how == .declined { return }
        if let n = ring.n, let me = Store.current?.me?.id, room?.reads[me] ?? 0 >= n { return }
        tell(ring, last?.how == nil ? nil : last)
    }

    private func end(_ ring: Ring, _ reason: CXCallEndedReason) {
        provider.reportCall(with: ring.id, endedAt: nil, reason: reason)
        over.insert(ring.call)
        self.ring = nil
    }

    // MARK: What the library says

    /// Somebody calls, and this phone is free.
    func rings(_ now: Calls.Shown) {
        patience?.cancel()
        patience = nil
        defer { Calls.shared.keepConnected() }
        if declined.contains(now.call) { return later { $0.hang() } }
        if ring?.call == now.call {
            ring?.expected = nil
            if !rung.contains(now.call) { return ring = nil }
            if let id = ring?.id { provider.reportCall(with: id, updated: update(now.room, video: now.video)) }
            if ring?.answer != nil { answer(now.call) }
            return
        }
        #if !targetEnvironment(simulator)
        // When both call each other, it is answered already.
        guard now.phase == .ringing, let id = Self.id(now.call) else { return }
        if let ring { end(ring, .unanswered) }
        rung.insert(now.call)
        ring = Ring(call: now.call, room: now.room, id: id)
        report(id, update(now.room, video: now.video), {}) { [self] outcome in
            guard ring?.call == now.call, outcome != .shown else { return }
            if outcome == .quiet { quiet[now.call] = ring }
            rung.remove(now.call)
            ring = nil
            Calls.shared.renew()
        }
        #endif
    }

    /// Something about it has changed.
    func goes(_ now: Calls.Shown) {
        guard ring?.call == now.call, now.phase == .linking || now.phase == .talking, let answer = ring?.answer else { return }
        ring?.answer = nil
        rung.remove(now.call)
        // From now on the system gives the sound to this app, and keeps it awake.
        answer.fulfill()
    }

    func ended(_ call: Calls.Shown, _ how: CallLine.How?) {
        over.insert(call.call)
        let shown = ring?.call == call.call ? ring : nil
        if let shown {
            shown.answer?.fail()
            let reason: CXCallEndedReason = switch how {
            case .missed, .cancelled, .busy: .unanswered
            case .elsewhere: .answeredElsewhere
            case .failed, .lost: .failed
            default: .remoteEnded
            }
            end(shown, reason)
        }
        guard let ring = shown ?? quiet.removeValue(forKey: call.call) else { return }
        if how == .missed || how == .cancelled { tell(ring, CallLine(video: call.video, how: .missed, secs: 0)) }
    }

    /// Signed out.
    func reset() {
        patience?.cancel()
        patience = nil
        if let ring { ring.answer?.fail(); end(ring, .failed) }
    }

    /// Not in the middle of what the library is being asked.
    private func later(_ work: @escaping @MainActor (Calls) -> Void) { Task { work(Calls.shared) } }

    // MARK: What the person does

    private func answer(_ call: String) {
        Task {
            guard await !Calls.shared.accept(), let ring, ring.call == call, let answer = ring.answer else { return }
            self.ring?.answer = nil
            answer.fail()
            // Nobody could be asked for the microphone, or they have refused it.
            end(ring, .failed)
            if Calls.shared.now?.call == call { Calls.shared.hang() }
            if !Calls.shared.isVisible { tell(ring, nil, body: "マイクの許可がないため、通話に出られませんでした。設定アプリで、このアプリにマイクを許可してください。") }
        }
    }

    /// In the app. The system shows the same.
    func mute(_ yes: Bool) {
        guard let ring else { return }
        control.request(CXTransaction(action: CXSetMutedCallAction(call: ring.id, muted: yes))) { @Sendable error in
            if error != nil { Task { @MainActor in Calls.shared.tell(Calls.Event(is: "mute", on: yes)) } }
        }
    }

    // MARK: Words

    /// The number of a call has as many digits as one of these.
    private static func id(_ call: String) -> UUID? {
        guard call.count == 32 else { return nil }
        var text = call
        for place in [20, 16, 12, 8] { text.insert("-", at: text.index(text.startIndex, offsetBy: place)) }
        return UUID(uuidString: text)
    }

    private func name(_ room: String?) -> String? {
        guard !Shared.settings.bool(forKey: Shared.hidesText), let name = room.flatMap({ Store.current?.callName($0) }), !name.isEmpty else { return nil }
        return name
    }

    private func update(_ room: String?, video: Bool) -> CXCallUpdate {
        let update = CXCallUpdate(), name = name(room) ?? "\(appName)の着信"
        (update.remoteHandle, update.localizedCallerName, update.hasVideo) = (CXHandle(type: .generic, value: name), name, video)
        (update.supportsHolding, update.supportsGrouping, update.supportsUngrouping, update.supportsDTMF) = (false, false, false, false)
        return update
    }

    /// Under the same name as what the server sends if this phone does not answer it, so that there is only one.
    private func tell(_ ring: Ring, _ line: CallLine?, body: String? = nil) {
        guard !Calls.shared.isVisible else { return }
        let content = UNMutableNotificationContent()
        (content.title, content.body, content.sound) = (name(ring.room) ?? "", body ?? line?.text(mine: false) ?? "不在着信", .default)
        content.threadIdentifier = ring.room
        content.userInfo = ring.sealed.map { ["m": $0] } ?? ["room": ring.room]
        if let unread = Note.open(content.userInfo)?.unread { content.badge = unread as NSNumber }
        UNUserNotificationCenter.current().add(UNNotificationRequest(identifier: ring.call, content: content, trigger: nil))
    }

    private enum Outcome { case shown, quiet, failed }
    private func report(_ id: UUID, _ update: CXCallUpdate, _ done: @escaping () -> Void, _ then: @escaping @MainActor (Outcome) -> Void) {
        nonisolated(unsafe) let done = done
        provider.reportNewIncomingCall(with: id, update: update) { @Sendable error in
            let outcome: Outcome = switch (error as? CXErrorCodeIncomingCallError)?.code {
            case nil: error == nil ? .shown : .failed
            case .filteredByDoNotDisturb, .filteredByBlockList: .quiet
            default: .failed
            }
            Task { @MainActor in
                then(outcome)
                done()
            }
        }
    }
}

extension PhoneCalls: @preconcurrency PKPushRegistryDelegate {
    func pushRegistry(_ registry: PKPushRegistry, didUpdate credentials: PKPushCredentials, for type: PKPushType) {
        let new = credentials.token.map { String(format: "%02x", $0) }.joined()
        guard new != token else { return }
        token = new
        // Otherwise it goes along once there is a connection.
        if let store = Store.current, store.online { Task { await store.registerPush() } }
    }
    func pushRegistry(_ registry: PKPushRegistry, didInvalidatePushTokenFor type: PKPushType) { token = nil }
    func pushRegistry(_ registry: PKPushRegistry, didReceiveIncomingPushWith payload: PKPushPayload, for type: PKPushType, completion: @escaping () -> Void) {
        came(payload.dictionaryPayload["m"] as? String, completion)
    }
}

extension PhoneCalls: @preconcurrency CXProviderDelegate {
    func providerDidReset(_ provider: CXProvider) {
        ring = nil
        Calls.shared.hang()
    }

    func provider(_ provider: CXProvider, perform action: CXAnswerCallAction) {
        guard let ring, ring.id == action.callUUID else { return action.fail() }
        self.ring?.answer = action
        // Otherwise as soon as the library knows of it.
        if ring.expected == nil { answer(ring.call) }
    }

    func provider(_ provider: CXProvider, perform action: CXEndCallAction) {
        action.fulfill()
        guard let ring, ring.id == action.callUUID else { return }
        over.insert(ring.call)
        self.ring = nil
        // Before the library has heard of it, the connection stays until it can say no.
        if ring.expected == nil { Calls.shared.hang() } else { declined.insert(ring.call) }
    }

    func provider(_ provider: CXProvider, perform action: CXSetMutedCallAction) {
        Calls.shared.tell(Calls.Event(is: "mute", on: action.isMuted))
        action.fulfill()
    }

    func provider(_ provider: CXProvider, timedOutPerforming action: CXAction) {
        guard action is CXAnswerCallAction, let ring, ring.id == (action as? CXCallAction)?.callUUID else { return }
        end(ring, .failed)
        Calls.shared.hang()
    }

    func provider(_ provider: CXProvider, didActivate session: AVAudioSession) {
        RTCAudioSession.sharedInstance().audioSessionDidActivate(session)
        RTCAudioSession.sharedInstance().isAudioEnabled = true
    }
    func provider(_ provider: CXProvider, didDeactivate session: AVAudioSession) {
        RTCAudioSession.sharedInstance().isAudioEnabled = false
        RTCAudioSession.sharedInstance().audioSessionDidDeactivate(session)
    }
}
#endif

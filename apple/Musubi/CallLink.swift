import AVFoundation
@preconcurrency import WebRTC

/// The connection between two devices, with voice and picture, encrypted from one to the other.
/// Both are always part of it, so that a camera can come and go without asking the other side again.
@MainActor @Observable
final class CallLink {
    /// What the other camera sees, and what mine does.
    private(set) var theirs: RTCVideoTrack?
    private(set) var mine: RTCVideoTrack?
    private(set) var isFront = true

    private typealias Step = @MainActor () async throws -> Void
    private let call: String
    @ObservationIgnored private let tell: (Calls.Event) -> Void
    /// One after another, in the order in which the library said so.
    @ObservationIgnored private let steps: AsyncStream<Step>.Continuation
    @ObservationIgnored private var link: RTCPeerConnection?
    @ObservationIgnored private var watcher: Watcher?
    @ObservationIgnored private var voice: RTCAudioTrack?
    @ObservationIgnored private var camera: RTCCameraVideoCapturer?
    @ObservationIgnored private var isFilming = false
    @ObservationIgnored private var isClosed = false

    /// Stays for the next call.
    private static let factory: RTCPeerConnectionFactory = {
        RTCInitializeSSL()
        return RTCPeerConnectionFactory(encoderFactory: RTCDefaultVideoEncoderFactory(), decoderFactory: RTCDefaultVideoDecoderFactory())
    }()
    private static let nothing = RTCMediaConstraints(mandatoryConstraints: nil, optionalConstraints: nil)

    init(_ call: String, _ servers: Task<[Calls.Server], Never>?, _ tell: @escaping (Calls.Event) -> Void) {
        (self.call, self.tell) = (call, tell)
        let (stream, steps) = AsyncStream<Step>.makeStream()
        self.steps = steps
        Task {
            // Without an answer, two devices in the same network still find each other.
            let patience = Task {
                try await Task.sleep(for: .seconds(4))
                servers?.cancel()
            }
            let known = await servers?.value ?? []
            patience.cancel()
            guard !isClosed else { return }
            do {
                try begin(known)
                for await step in stream { try await step() }
            } catch { say(Calls.Event(is: "broken")) }
        }
    }

    private func say(_ event: Calls.Event) {
        guard !isClosed else { return }
        var event = event
        event.call = call
        tell(event)
    }

    private func begin(_ servers: [Calls.Server]) throws {
        let how = RTCConfiguration()
        how.iceServers = servers.map { RTCIceServer(urlStrings: $0.urls, username: $0.username, credential: $0.credential) }
        how.sdpSemantics = .unifiedPlan
        how.bundlePolicy = .maxBundle
        how.rtcpMuxPolicy = .require
        // From Wi-Fi to the mobile network and back without a gap.
        how.continualGatheringPolicy = .gatherContinually
        // Every address that leads nowhere costs time: see `is_of_use` in calls.rs. And try them faster than usual.
        how.tcpCandidatePolicy = .disabled
        how.disableLinkLocalNetworks = true
        how.iceCheckIntervalWeakConnectivity = 20
        let watcher = Watcher(self)
        guard let link = Self.factory.peerConnection(with: how, constraints: Self.nothing, delegate: watcher) else { throw TalkError(word: "trouble") }
        (self.link, self.watcher) = (link, watcher)
        let voice = Self.factory.audioTrack(with: Self.factory.audioSource(with: Self.nothing), trackId: "voice")
        let film = Self.factory.videoSource()
        let picture = Self.factory.videoTrack(with: film, trackId: "picture")
        picture.isEnabled = false
        // Not as transceivers: whoever answers uses those of the offer.
        link.add(voice, streamIds: ["call"])
        link.add(picture, streamIds: ["call"])
        (self.voice, mine, camera) = (voice, picture, RTCCameraVideoCapturer(delegate: film))
    }

    func use(microphone: Bool, camera: Bool) {
        steps.yield { [self] in
            voice?.isEnabled = microphone
            mine?.isEnabled = camera
            guard camera != isFilming else { return }
            isFilming = camera
            if camera { film() } else { self.camera?.stopCapture() }
        }
    }

    func turnCamera() {
        steps.yield { [self] in
            guard isFilming else { return }
            isFront.toggle()
            film()
        }
    }

    /// Without a camera, the call goes on without a picture.
    private func film() {
        let all = RTCCameraVideoCapturer.captureDevices()
        guard let camera, let device = all.first(where: { $0.position == (isFront ? .front : .back) }) ?? all.first else { return }
        let formats = RTCCameraVideoCapturer.supportedFormats(for: device)
        let best = formats.min { a, b in Self.distance(a) < Self.distance(b) }
        guard let best else { return }
        let most = best.videoSupportedFrameRateRanges.map(\.maxFrameRate).max() ?? 30
        camera.startCapture(with: device, format: best, fps: Int(min(most, 30)))
    }
    private static func distance(_ format: AVCaptureDevice.Format) -> Int32 {
        let size = CMVideoFormatDescriptionGetDimensions(format.formatDescription)
        return abs(size.width - 1280) + abs(size.height - 720)
    }

    func offer(_ turn: Int) {
        steps.yield { [self] in
            guard let link else { return }
            let how = RTCMediaConstraints(mandatoryConstraints: turn > 1 ? ["IceRestart": "true"] : nil, optionalConstraints: nil)
            let sdp = try await made { link.offer(for: how, completionHandler: $0) }
            try await set { link.setLocalDescription(RTCSessionDescription(type: .offer, sdp: sdp), completionHandler: $0) }
            say(Calls.Event(is: "made", turn: turn, sdp: sdp))
        }
    }

    func answer(_ turn: Int, _ offer: String) {
        steps.yield { [self] in
            guard let link else { return }
            try await set { link.setRemoteDescription(RTCSessionDescription(type: .offer, sdp: offer), completionHandler: $0) }
            let sdp = try await made { link.answer(for: Self.nothing, completionHandler: $0) }
            try await set { link.setLocalDescription(RTCSessionDescription(type: .answer, sdp: sdp), completionHandler: $0) }
            say(Calls.Event(is: "made", turn: turn, sdp: sdp))
        }
    }

    func take(_ turn: Int, _ answer: String) {
        steps.yield { [self] in
            guard let link else { return }
            try await set { link.setRemoteDescription(RTCSessionDescription(type: .answer, sdp: answer), completionHandler: $0) }
            say(Calls.Event(is: "took", turn: turn))
        }
    }

    func add(_ candidate: String, _ mid: String?, _ line: Int32) {
        steps.yield { [self] in try? await link?.add(RTCIceCandidate(sdp: candidate, sdpMLineIndex: line, sdpMid: mid)) }
    }

    func close() {
        isClosed = true
        steps.finish()
        camera?.stopCapture()
        voice?.isEnabled = false
        link?.close()
        (theirs, mine, voice, camera, link, watcher) = (nil, nil, nil, nil, nil, nil)
    }

    private func made(_ ask: (@escaping @Sendable (RTCSessionDescription?, (any Error)?) -> Void) -> Void) async throws -> String {
        try await withCheckedThrowingContinuation { done in
            ask { sdp, error in
                if let sdp { done.resume(returning: sdp.sdp) } else { done.resume(throwing: error ?? TalkError(word: "trouble")) }
            }
        }
    }

    private func set(_ ask: (@escaping @Sendable ((any Error)?) -> Void) -> Void) async throws {
        try await withCheckedThrowingContinuation { (done: CheckedContinuation<Void, any Error>) in
            ask { error in if let error { done.resume(throwing: error) } else { done.resume() } }
        }
    }

    // MARK: What happens to it, on threads of its own

    private final class Watcher: NSObject, RTCPeerConnectionDelegate {
        private struct Weak: @unchecked Sendable { weak var link: CallLink? }
        private let owner: Weak
        init(_ link: CallLink) { owner = Weak(link: link) }

        /// In the order in which it happened.
        private func tell(_ work: @escaping @Sendable @MainActor (CallLink) -> Void) {
            DispatchQueue.main.async { [owner] in MainActor.assumeIsolated { if let link = owner.link { work(link) } } }
        }

        func peerConnection(_: RTCPeerConnection, didGenerate found: RTCIceCandidate) {
            let (sdp, mid, line) = (found.sdp, found.sdpMid, found.sdpMLineIndex)
            tell { $0.say(Calls.Event(is: "found", candidate: .init(candidate: sdp, mid: mid, line: line))) }
        }
        func peerConnection(_: RTCPeerConnection, didChange state: RTCPeerConnectionState) {
            switch state {
            case .connected: tell { $0.say(Calls.Event(is: "link", up: true)) }
            case .disconnected, .failed: tell { $0.say(Calls.Event(is: "link", up: false)) }
            default: break
            }
        }
        func peerConnection(_: RTCPeerConnection, didAdd receiver: RTCRtpReceiver, streams _: [RTCMediaStream]) {
            nonisolated(unsafe) let track = receiver.track as? RTCVideoTrack
            guard track != nil else { return }
            tell { if !$0.isClosed { $0.theirs = track } }
        }
        func peerConnection(_: RTCPeerConnection, didChange _: RTCSignalingState) {}
        func peerConnection(_: RTCPeerConnection, didAdd _: RTCMediaStream) {}
        func peerConnection(_: RTCPeerConnection, didRemove _: RTCMediaStream) {}
        func peerConnectionShouldNegotiate(_: RTCPeerConnection) {}
        func peerConnection(_: RTCPeerConnection, didChange _: RTCIceConnectionState) {}
        func peerConnection(_: RTCPeerConnection, didChange _: RTCIceGatheringState) {}
        func peerConnection(_: RTCPeerConnection, didRemove _: [RTCIceCandidate]) {}
        func peerConnection(_: RTCPeerConnection, didOpen _: RTCDataChannel) {}
    }

    // MARK: Sound. WebRTC wants to know of every change.

    #if os(iOS)
    /// `bySystem`: it only says what the sound is for. The system begins and ends it: see PhoneCalls.
    static func takeSound(video: Bool, bySystem: Bool) {
        let how = RTCAudioSessionConfiguration.webRTC()
        how.category = AVAudioSession.Category.playAndRecord.rawValue
        // With a picture it is loud by itself, unless headphones are there.
        how.mode = (video ? AVAudioSession.Mode.videoChat : .voiceChat).rawValue
        how.categoryOptions = [.allowBluetoothHFP]
        RTCAudioSessionConfiguration.setWebRTC(how)
        change {
            $0.useManualAudio = bySystem
            if bySystem { $0.isAudioEnabled = false; try $0.setConfiguration(how) } else { try $0.setConfiguration(how, active: true) }
        }
    }
    static func leaveSound() { change { try $0.setActive(false) } }
    static func speaker(_ yes: Bool) { change { try $0.overrideOutputAudioPort(yes ? .speaker : .none) } }

    private static func change(_ work: (RTCAudioSession) throws -> Void) {
        let session = RTCAudioSession.sharedInstance()
        session.lockForConfiguration()
        defer { session.unlockForConfiguration() }
        try? work(session)
    }
    #endif
}

import Foundation
import Observation
#if os(iOS)
import UIKit
#endif

@MainActor @Observable
final class Store {
    private var session = Keychain.session { didSet { Keychain.session = session } }
    var token: String? { session?.token }
    /// Signed in, but no other device of mine has let this one in yet.
    var waiting: Bool { session?.active == false }
    private(set) var me: User? = Keychain.session?.user
    /// True once the server has told what there is.
    private(set) var loaded = false
    /// The server ended the sign-in, not the person.
    private(set) var wasEnded = false
    private(set) var friends: [User] = []
    private(set) var requests: [User] = []
    /// Came in through my invite, and I have not looked at them yet.
    private(set) var joined: [User] = []
    private(set) var rooms: [Room] = []
    /// Text typed but not sent, by room.
    var drafts: [String: String] = [:] { didSet { saveSoon() } }
    /// The newest messages of the chats that were opened. The vault has all of them.
    private(set) var messages: [String: [Message]] = [:]
    private(set) var outgoing: [Outgoing] = []
    private(set) var photos: [SendingPhoto] = []
    /// Chats with messages before those on screen.
    private(set) var hasEarlier: Set<String> = []
    /// Why messages of a chat still wait, although there is a connection.
    private(set) var waitingFor: [String: String] = [:]
    /// Who is typing, by room, with the time it stops being shown.
    private(set) var typing: [String: (user: String, until: Date)] = [:]
    private(set) var online = true
    /// Since when there has been no connection, if there is none now.
    private(set) var brokenAt = Date.now
    var error: String?
    /// The invite link that opened the app, kept through sign-up until it is shown.
    var openedInvite: Invite.Code?
    /// The same for a device or a bot, but only while signed in.
    var openedCode: OpenedCode?

    private(set) var keys: MyKeys?
    /// My own list, once its signatures were checked. The names and dates in `keys` are only the server's word.
    private(set) var mine: Listed?
    /// A new recovery code, until its owner has kept it.
    private(set) var codeToKeep: String?
    /// The account screen shows the code itself, because it covers the main one.
    var accountIsOpen = false
    /// Consent belongs to the person, not to the device.
    var aiAllowed = false {
        didSet {
            if let account { UserDefaults.standard.set(aiAllowed, forKey: "aiAllowed:\(account)") }
            // They have a button each, for whoever still wants them answered.
            if !aiAllowed { queued = [] }
        }
    }
    /// The same for the AI that draws stickers, which another company runs.
    var stickerAiAllowed = false {
        didSet { if let account { UserDefaults.standard.set(stickerAiAllowed, forKey: "stickerAi:\(account)") } }
    }
    /// Stickers that I have made, the newest first. Only this device has them.
    private(set) var stickers: [OwnSticker] = []
    /// Goes on when its page is closed.
    let maker = StickerMaker()

    enum Doubt: Hashable {
        /// Their key is not the one this device knows. The new list, to accept once they confirm it.
        case newKey(String)
        /// They had this name before. The key is the same.
        case renamed(String)
        /// The server's answer contradicts itself.
        case mismatch
        /// Their account has ended. If they began anew, the other one is somebody else at first.
        case closed(begunAnew: Bool)
    }
    /// Why nothing can be sent in a chat right now.
    enum Stop: Hashable {
        case person(User, Doubt)
        /// Someone brought me in, and these people are there. I say whether that is right.
        case invited([User])
        /// I am in there on another device. These people are there, whom this one does not know yet.
        case another([User])
        /// Another device of mine, or whoever made the group, has yet to let this one in.
        case starting
        case out
        /// Not who belongs in a chat of its kind, whatever this device knew before.
        case broken
    }
    private(set) var doubts: [String: Doubt] = [:]
    private var strangers: [String: Stop] = [:]
    @ObservationIgnored private var people = People(account: Keychain.session?.user.id ?? "")
    /// The lists already compared, by person.
    private var checked: [String: String] = [:]
    /// Made once per ticket. A second key would leave the first one's code behind.
    @ObservationIgnored private var newcomer: (ticket: Ticket, mine: Listed, recovery: Recovery)?

    /// People I added or accepted myself, who may be new to this device.
    @ObservationIgnored private var vouched: Set<String> = []
    /// Goes up with every key remembered. An answer asked for before that may be out of date.
    @ObservationIgnored private var pinWrites = 0
    /// To look at it again with what my other devices know.
    @ObservationIgnored private var lastHome: Home?
    /// Answers for the home screen are only used in the order they were asked for.
    @ObservationIgnored private var homes = (asked: 0, used: 0)
    /// The recovery code is being replaced, so the one that opens the package may be the old one.
    @ObservationIgnored private var swapping = false

    /// What became of my history the last time this device looked.
    private(set) var history: Talk.History?
    private(set) var ledger: Talk.Ledger?
    /// Everything there is comes in for the first time.
    private(set) var catchingUp = false
    /// What I am writing an answer to, by room.
    var replying: [String: Message] = [:]
    /// What a chat should show as soon as it is open.
    struct Jump: Equatable { let room: String, seq: Int64 }
    var jump: Jump?
    /// My other devices, after I came back with the code: any of them may be lost.
    private(set) var oldDevices: [MyKeys.Device] = []

    /// Sheets on screen, the front one last. Warnings must appear on that one.
    var sheets: [UUID] = []
    /// The wish to start over that I have already been asked about.
    var seenRestart: MyKeys.Restart?
    /// Another device that wants to begin again without my key.
    var intruder: MyKeys.Restart? {
        keys?.restart.flatMap { $0.device == thisDevice || $0 == seenRestart ? nil : $0 }
    }

    /// There is one. The system may start the app for a call, without anything on screen.
    private(set) static var current: Store?
    static func ifPossible() -> Store? {
        if let current { return current }
        do { _ = try Keychain.certainSession() } catch { return nil }
        current = Store()
        return current
    }

    init() {
        loadConsent()
        // What was here last time is on screen before the network answers. If that fails, it is
        // tried again when connecting.
        if session?.active == true { try? openVault() }
    }

    @ObservationIgnored private var vault: Vault?
    @ObservationIgnored private var talk: Talk?
    /// What this device knows about each chat, and what the server says there is.
    @ObservationIgnored private var chats: [String: Talk.Chat] = [:]
    /// What was agreed on, from the last time, until `synced`.
    @ObservationIgnored private var keptPlans: [String: [Card]] = [:]
    @ObservationIgnored private var keptTasks: [String: [UserTask]] = [:]
    @ObservationIgnored private var listed: [Room] = []
    /// When this device asked for them.
    @ObservationIgnored private var listedAt = Date.distantPast
    /// `chats` is from now, not from the last time.
    private var synced = false
    /// The answers of the server were checked since the app started, so messages may go out.
    @ObservationIgnored private var ready = false
    @ObservationIgnored private var shown: [String: Int] = [:]
    @ObservationIgnored private var savedDrafts: [String: String] = [:]
    @ObservationIgnored private var saving: Task<Void, Never>?
    @ObservationIgnored private var syncing = false
    @ObservationIgnored private var storageFailed = false
    @ObservationIgnored private var syncAgain = false
    @ObservationIgnored private var flushing = false
    @ObservationIgnored private var sendingPhotos = false
    @ObservationIgnored private var retrying: Task<Void, Never>?
    /// Looks again after the server failed for some chat.
    @ObservationIgnored private var looking: (task: Task<Void, Never>?, wait: Double) = (nil, 5)
    /// Everyone seen so far. What somebody said keeps their name after they have left.
    @ObservationIgnored private var seen: [String: User] = [:]

    /// The chat on screen. New messages there count as read.
    private(set) var openRoom: String?

    @ObservationIgnored private var socket: URLSessionWebSocketTask?
    @ObservationIgnored private var lastTyping = Date.distantPast

    func room(_ id: String) -> Room? { rooms.first { $0.id == id } }

    // MARK: Signing in

    /// What signing in does to the account that was used here. Its unsent messages would go.
    enum Switch: Hashable { case none, other, begunAnew }
    func replaces(_ account: String, handle: String?) throws -> Switch {
        guard let last = try Keychain.certainLast(), last.id != account else { return .none }
        // The same ID with another number: either I began anew elsewhere, or somebody pretends that.
        return last.handle == handle ? .begunAnew : .other
    }

    /// A phone number or Apple account was proved, and it has an account.
    func signIn(with ticket: Ticket) async throws {
        let known = try device(for: ticket.account)
        do {
            start(try await signIn(ticket, on: known))
        } catch let error as APIError where error.status == 409 {
            // It can only come back as a new device. But the old key goes only once the signed
            // list shows that it was removed: the server's word alone must not be enough.
            let pin = People(account: ticket.account)[ticket.account]?.pin
            guard let list = error.list else { throw error }
            var changed = false
            let now: Listed
            do { now = try Keys.check(ticket.account, list, pin: pin) } catch let problem as KeyError where problem.word == "changed" {
                // Perhaps I began again elsewhere. The new device waits, and the owner is asked.
                (now, changed) = (try Keys.check(ticket.account, list, pin: nil), true)
            }
            guard now.removed.contains(known.public) else { throw error }
            let new = try Keys.newDevice()
            let session = try await signIn(ticket, on: new)
            // Without a record of my own, any list looks good.
            let before = Keychain.before(for: ticket.account)
            if changed || pin == nil, !before.contains(where: { $0.public == known.public }) { try Keychain.save(before: before + [known], for: ticket.account) }
            try Keychain.save(new, for: ticket.account)
            start(session)
        }
        if waiting { await checkWaiting() } else { _ = try? await loadKeys() }
    }

    /// Which account a recovery code belongs to.
    func find(byCode code: String) async throws -> Findings {
        do {
            let found: Findings = try await API.call("POST", "/v1/find", token: nil, body: ["finder": Keys.finder(code)])
            // Only the code can tell whether this is really its account.
            _ = try Keys.tryCode(found.account, found.list, pin: People(account: found.account)[found.account]?.pin, code: code, sealed: found.sealed)
            return found
        } catch let error as APIError where error.status == 404 { throw KeyError(word: "wrong_code") }
    }

    /// Goes back to an account with its code, from a number that it does not know yet.
    func comeBack(to found: Findings, with ticket: Ticket, code: String) async throws {
        let account = found.account
        var device = try device(for: account)
        let pin = People(account: account)[account]?.pin
        let now = try Keys.check(account, found.list, pin: pin)
        if (now.active + now.removed).contains(device.public) {
            let before = Keychain.before(for: account)
            if !before.contains(where: { $0.public == device.public }) { try Keychain.save(before: before + [device], for: account) }
            device = try Keys.newDevice()
            try Keychain.save(device, for: account)
        }
        let approval = try Keys.swapLogin(account, found.list, pin: pin, code: code, sealed: found.sealed, ticket: ticket.ticket)
        let body = try proof(of: device, for: ticket).merging(["finder": Keys.finder(code), "approval": approval]) { $1 }
        let session: Session = try await API.call("POST", "/v1/return", token: nil, body: body)
        guard session.user.id == account else { throw KeyError(word: "bad_list") }
        start(session)
        try await recover(with: code)
    }

    private func signIn(_ ticket: Ticket, on device: Keys.Device) async throws -> Session {
        try same(ticket, await API.call("POST", "/v1/signin", token: nil, body: proof(of: device, for: ticket)))
    }

    /// What is remembered here is kept by account, so the server must not mix accounts up.
    private func same(_ ticket: Ticket, _ session: Session) throws -> Session {
        guard session.user.id == ticket.account else { throw KeyError(word: "bad_list") }
        return session
    }

    func signUp(with ticket: Ticket, handle: String, name: String) async throws {
        let account = ticket.account
        if newcomer?.ticket != ticket {
            // A new account has an id never seen here. Otherwise the server wants me to replace my own key.
            let before = People(account: account)
            guard !before.damaged, before[account] == nil, Keychain.codes(for: account).isEmpty else { throw KeyError(word: "bad_list") }
        }
        let device = try device(for: account)
        if newcomer?.ticket != ticket {
            let (mine, recovery) = try Keys.newPerson(account, on: device)
            newcomer = (ticket, mine, recovery)
        }
        guard let newcomer else { return }
        // Kept before asking: if the answer gets lost, the account may exist all the same.
        try Keychain.save(codes: [newcomer.recovery.code], for: account)
        var people = People(account: account)
        try people.remember(account, newcomer.mine.pin)
        unkept(true, account)
        let body = try proof(of: device, for: ticket).merging(
            ["handle": handle, "name": name, "list": newcomer.mine.list, "sealed": newcomer.recovery.sealed, "box": newcomer.recovery.box]) { $1 }
        start(try same(ticket, await API.call("POST", "/v1/signup", token: nil, body: body)))
        self.newcomer = nil
        codeToKeep = newcomer.recovery.code
    }

    /// Whether nobody has this ID yet, or nothing if the server does not say. Signing up finds out in any case.
    func isFree(_ handle: String, for ticket: Ticket) async -> Bool? {
        let said: [String: Bool]? = try? await API.call("POST", "/v1/signup/check", token: nil, body: ["ticket": ticket.ticket, "handle": handle])
        return said?["free"]
    }

    private func device(for account: String) throws -> Keys.Device {
        if let known = try Keychain.certainDevice(for: account) { return known }
        let new = try Keys.newDevice()
        try Keychain.save(new, for: account)
        return new
    }

    private func proof(of device: Keys.Device, for ticket: Ticket) throws -> [String: String] {
        ["ticket": ticket.ticket, "device": device.public, "device_name": deviceName,
         "signature": try Keys.signature(device, ticket: ticket.ticket)]
    }

    private func start(_ new: Session) {
        // Someone else's chats and unsent messages must not show up here.
        if me?.id != new.user.id {
            forget()
            Photos.forget()
        }
        Vault.eraseOthers(than: new.user.id, kept: UserDefaults.standard.string(forKey: "before:\(new.user.id)"))
        leaving(false, new.user.id)
        people = People(account: new.user.id)
        (session, me, wasEnded) = (new, new.user, false)
        Keychain.last = nil
        loadConsent()
    }

    private func loadConsent() {
        guard let account else { return }
        aiAllowed = UserDefaults.standard.bool(forKey: "aiAllowed:\(account)")
        stickerAiAllowed = UserDefaults.standard.bool(forKey: "stickerAi:\(account)")
    }

    /// Takes this device off my list, then forgets everything on it. If my list is in doubt, it
    /// can only end the sign-in.
    func signOut() async throws {
        Calls.shared.hang()
        guard let account else { return }
        if Keychain.start(for: account) != nil {
            // My new beginning may have taken effect unnoticed. Then its code must be shown first.
            let waited = waiting
            try await loadKeys()
            if waited, !waiting { return }
        }
        do {
            if waiting { throw KeyError(word: "not_listed") }
            try await change(remove: [try myDevice().public])
        } catch is KeyError {
            if waiting, mine == nil {
                _ = try? await loadKeys()
                // Let in meanwhile, or already signed out.
                guard self.account == account, waiting else { return }
            }
            let out: Empty? = try? await API.call("POST", "/v1/logout", token: token)
            guard self.account == account else { return }
            // Only a checked list without this device may cost me my key, not the server's word.
            // While waiting, nothing here may go: it is all that is left of an ended sign-in.
            if waiting || myDoubt != nil || mine?.active.contains(thisDevice ?? "") != false || !Keychain.before(for: account).isEmpty {
                // Otherwise the new beginning still waits on the server, and needs its code.
                if out != nil { try? Keychain.save(nil as NewStart?, for: account) }
                end()
                return wasEnded = false
            }
        }
        if self.account == account { leave(account) }
    }

    /// Set while this device takes itself off, in case the answer gets lost.
    private func leaving(_ value: Bool, _ account: String) { UserDefaults.standard.set(value, forKey: "leaving:\(account)") }

    /// The person is done with this device.
    private func leave(_ account: String) {
        // If the app is killed on the way, the next refusal by the server finishes this.
        leaving(true, account)
        close()
        Vault.erase(account)
        Photos.forget()
        try? Keychain.save(nil as Keys.Device?, for: account)
        try? Keychain.save(before: [], for: account)
        try? Keychain.save(nil as NewStart?, for: account)
        Keychain.forgetLocalCode(for: account)
        Keychain.last = nil
        disconnect()
        leaving(false, account)
        for name in ["aiAllowed", "stickerAi"] { UserDefaults.standard.removeObject(forKey: "\(name):\(account)") }
        (aiAllowed, stickerAiAllowed, wasEnded) = (false, false, false)
        forget()
    }

    /// The server no longer accepts this sign-in. What is on the device stays for the next one:
    /// the server alone must not be able to erase it.
    private func end() {
        guard let user = session?.user else { return }
        if UserDefaults.standard.bool(forKey: "leaving:\(user.id)") { return leave(user.id) }
        Keychain.last = user
        disconnect()
        wasEnded = true
    }

    private func disconnect() {
        saveNow()
        close()
        session = nil
        socket?.cancel()
        (keys, mine, openRoom, codeToKeep, seenRestart) = (nil, nil, nil, nil, nil)
        (history, oldDevices, catchingUp) = (nil, [], false)
    }

    private func close() {
        Calls.shared.reset()
        saving?.cancel()
        retrying?.cancel()
        looking.task?.cancel()
        talk?.stop()
        vault?.close()
        (vault, talk, ready, synced, saving) = (nil, nil, false, false, nil)
        (thinking, queued) = (nil, [])
        // Nobody would hear of it if one were cancelled.
        Reminders.set([], [])
        #if os(iOS)
        Push.forget()
        #endif
    }

    private func forget() {
        (me, loaded, people, lastHome) = (nil, false, People(), nil)
        (doubts, strangers, checked, codeToKeep, vouched) = ([:], [:], [:], nil, [])
        ledger = nil
        (friends, requests, joined, rooms) = ([], [], [], [])
        (chats, keptPlans, keptTasks, listed, waitingFor, seen) = ([:], [:], [:], [], [:], [:])
        (told, written, namedDesk) = ([:], [:], nil)
        (messages, outgoing, photos, typing, drafts) = ([:], [], [], [:], [:])
        (replying, jump, stickers) = ([:], nil, [])
        maker.forget()
        (savedDrafts, shown, hasEarlier) = ([:], [:], [])
    }

    // MARK: My devices

    private var account: String? { session?.user.id }
    var thisDevice: String? { account.flatMap(Keychain.device(for:))?.public }

    private func myDevice() throws -> Keys.Device {
        guard let account, let device = Keychain.device(for: account) else { throw KeyError(word: "not_listed") }
        return device
    }

    private func remember(_ id: String, _ pin: Pin, met: Bool? = nil, compared: Bool = false, as user: User? = nil, called name: String? = nil, settles: Bool = false) throws {
        if people[id]?.pin != pin { pinWrites += 1 }
        try people.remember(id, pin, met: met, compared: compared, as: user, called: name, settles: settles || id == account)
    }

    @discardableResult func loadKeys() async throws -> MyKeys {
        guard let account, let token else { throw CancellationError() }
        do {
            var tries = 0
            while true {
                let before = pinWrites
                let new: MyKeys = try await API.call("GET", "/v1/keys", token: token)
                guard account == self.account else { throw CancellationError() }
                tries += 1
                // Something newer was learned while this was on its way.
                if before != pinWrites, tries < 3 { continue }
                if new.user.id != account { try beginAnew(new, instead: account) }
                take(new, for: new.user.id)
                await giveBox(new)
                return new
            }
        } catch let error as APIError where error.status == 401 {
            if token == self.token { end() }
            throw error
        }
    }

    /// The new account that this device asked for has taken the place of the lost one. Only that one:
    /// the server cannot lead me anywhere else.
    private func beginAnew(_ new: MyKeys, instead old: String) throws {
        guard let begun = Keychain.start(for: old), begun.account == new.user.id, let device = Keychain.device(for: old), begun.device == device.public,
              let token else { throw KeyError(word: "bad_list") }
        let now = try Keys.check(begun.account, new.list, pin: begun.pin)
        // Everything is kept under the new number first. If this is interrupted, it is done again.
        try Keychain.save(device, for: begun.account)
        try Keychain.save(codes: [begun.recovery.code], for: begun.account)
        var people = People(account: begun.account)
        try people.remember(begun.account, now.pin)
        unkept(true, begun.account)
        UserDefaults.standard.set(old, forKey: "before:\(begun.account)")
        start(Session(token: token, user: new.user, active: new.active))
        try? Keychain.save(nil as NewStart?, for: old)
        try? Keychain.save(nil as Keys.Device?, for: old)
    }

    /// Lets my other devices leave the key of my history for a code from before there was one.
    private func giveBox(_ now: MyKeys) async {
        guard let account, !waiting, now.codeN == 0, !swapping, let code = currentCode(now), let device = try? myDevice(),
              let box = try? Keys.firstBox(account, now, pin: people[account]?.pin, by: device, code: code) else { return }
        let _: Empty? = try? await API.call("PUT", "/v1/history/box", token: token, body: ["box": box])
    }

    /// Everything about my own list is decided here, however the news arrived.
    private func take(_ new: MyKeys, for account: String) {
        keys = new
        let me = thisDevice ?? ""
        do {
            let now = try Keys.check(account, new.list, pin: people[account]?.pin)
            if people[account] == nil, people.damaged || people.unsure.contains(account) { throw KeyError(word: "changed") }
            try remember(account, now.pin)
            (mine, doubts[account]) = (now, nil)
        } catch {
            mine = nil
            // The key of an account never changes. I am only asked if this device has lost its record.
            let lost = people[account] == nil || people.unsure.contains(account)
            doubts[account] = lost && (error as? KeyError)?.word == "changed" ? .newKey(new.list) : .mismatch
        }
        let active = new.active && mine?.active.contains(me) == true
        if let mine, !active, let before = Keychain.before(for: account).first(where: { mine.active.contains($0.public) }),
           (try? Keychain.save(before, for: account)) != nil {
            // The list that made me take a new key was made up: the old one is still good.
            try? Keychain.save(before: [], for: account)
            return end()
        }
        if active != session?.active, let old = session { session = Session(token: old.token, user: old.user, active: active) }
        guard active else { return }
        leaving(false, account)
        // Let in after all, so there is no need for a new account.
        if Keychain.start(for: account) != nil { try? Keychain.save(nil as NewStart?, for: account) }
        if let mine, UserDefaults.standard.bool(forKey: "old:\(account)") {
            oldDevices = new.devices.filter { $0.key != me && mine.active.contains($0.key) }
            // Those that are added later are not old ones.
            if oldDevices.isEmpty { oldDevicesAreHere() }
        }
        if !swapping, UserDefaults.standard.bool(forKey: "unkept:\(account)"), let code = currentCode(new), code != codeToKeep { codeToKeep = code }
    }

    /// My own key is another one now. True if I began again on another device.
    /// Their key is not in the public record, and I have not compared it myself.
    func isUnlisted(_ id: String) -> Bool {
        ledger?.faults.contains { $0.kind == .person && $0.account == id } == true && comparisons[id] == nil
    }

    /// Whose key I have compared, here or on another device of mine, and which comparison it was.
    private var comparisons: [String: Int] {
        var all = people.known.mapValues(\.count)
        for (id, told) in people.told ?? [:] where people[id]?.pin.person == told.person { all[id] = max(all[id] ?? 0, told.count) }
        return all.filter { $0.value > 0 }
    }

    /// What of it concerns me still. A key that I have compared myself is beyond doubt.
    var ledgerFaults: [Talk.Ledger.Fault] {
        (ledger?.faults ?? []).filter { $0.kind != .person || isUnlisted($0.account) }
    }

    /// False keys of people about whom no chat asks, mostly because they are gone.
    var ledgerFaultsOfTheGone: [Talk.Ledger.Fault] {
        // By what is on screen. The server could name them in a room that nobody sees.
        let asked = Set(rooms.compactMap { room -> String? in
            // Only this question speaks of the record.
            if case .person(let user, .newKey) = stop(in: room) { user.id } else { nil }
        })
        return synced ? ledgerFaults.filter { $0.kind == .person && !asked.contains($0.account) } : []
    }

    /// As this device knows them. The server may call them something else once they are gone.
    func knownName(_ id: String) -> String { people[id]?.name ?? user(id).name }

    private var names: [String: String] {
        let all = (me.map { [$0] } ?? []) + friends + listed.flatMap(\.members)
        // By what I know them. Another one from the server is a doubt, and must not be what is looked up.
        return Dictionary(all.filter { !$0.handle.isEmpty }.map { ($0.id, people.handle(of: $0.id) ?? $0.handle) }) { a, _ in a }
    }

    /// Nobody could tell for days whether the keys are right.
    var isLedgerLate: Bool {
        guard let ledger else { return false }
        let day: Int64 = 86_400_000
        return ledger.since.map { Date.now.ms - $0 > 3 * day } == true || ledger.at > 0 && ledger.at - ledger.made > day
    }

    func readLedger(_ faults: [Talk.Ledger.Fault]) async {
        await attempt {
            guard let talk = self.talk, self.synced else { throw APIError(status: 0, text: "接続中です。少し待ってから、もう一度お試しください。") }
            try await talk.ledgerRead(faults.map(\.id))
            try await self.reload()
        }
    }

    var myDoubt: Doubt? { account.flatMap { doubts[$0] } }

    func acceptMyNewKey(_ list: String) async throws {
        guard let account, doubts[account] == .newKey(list) else { throw Self.changedMeanwhile }
        let now = try Keys.check(account, list, pin: nil)
        try remember(account, now.pin)
        // If my old key is on it after all, that one comes back.
        if !Keychain.before(for: account).contains(where: { now.active.contains($0.public) }) { try? Keychain.save(before: [], for: account) }
        try await loadKeys()
    }

    /// While waiting: goes in once another device allows it.
    func checkWaiting() async {
        guard waiting else { return }
        _ = try? await loadKeys()
    }

    /// iCloud Keychain has brought the recovery code here. It is not used unasked: a couple may
    /// share an Apple account, but not their conversations.
    var hasCode: Bool { keys.map { currentCode($0) != nil } ?? false }

    func recoverWithSavedCode() async throws {
        guard let code = currentCode(try await loadKeys()) else { throw KeyError(word: "wrong_code") }
        try await recover(with: code)
    }

    func recover(with code: String) async throws {
        guard let account else { return }
        let now = try await loadKeys()
        let (mine, parcel) = try Keys.recover(account, now, pin: people[account]?.pin, on: myDevice(), code: code)
        // Whoever comes back this way may have lost the phone before. That is asked next.
        UserDefaults.standard.set(true, forKey: "old:\(account)")
        struct Input: Encodable { let list: String, parcel: String? }
        let _: Empty = try await API.call("PUT", "/v1/keys/list", token: token, body: Input(list: mine.list, parcel: parcel))
        try? remember(account, mine.pin)
        try? Keychain.save(codes: [Keys.tryCode(account, mine.list, pin: mine.pin, code: code, sealed: now.sealed)], for: account)
        try await loadKeys()
    }

    /// Taking a device off may close the only way to the conversations from before.
    var beforeRemoving: String {
        history == .waiting && !hasCode ? "前の会話が、まだこの端末に届いていません。先に「スマホを替える・なくした」の「復元コードで受け取る」を使わないと、受け取れなくなることがあります。\n" : ""
    }

    /// Every device that is still on the list is at hand.
    func oldDevicesAreHere() {
        if let account { UserDefaults.standard.removeObject(forKey: "old:\(account)") }
        oldDevices = []
    }

    func allow(_ key: String) async throws { try await change(add: [key]) }

    /// Takes lost devices off and makes the recovery code they may know useless. Returns false if
    /// the code could not be replaced because it is not on this device.
    func remove(devices lost: [String]) async throws -> Bool {
        guard let account else { return false }
        guard !swapping else { throw APIError(status: 1, text: "前の変更がまだ終わっていません。少し待ってから、もう一度お試しください。") }
        if history == .waiting, !lost.isEmpty, let code = currentCode(try await loadKeys()) {
            // What the lost device left for the code counts only as long as that is on the list.
            do { try await bringHistory(with: code) } catch let error as KeyError where error.word == "nothing_left" {}
        }
        swapping = true
        defer { swapping = false }
        let now = try await loadKeys()
        guard let old = currentCode(now) else {
            try await change(remove: lost)
            return false
        }
        let new = try Keys.newCode(account, now, pin: people[account]?.pin, by: myDevice(), code: old, atLeast: people.boxNumber)
        // An earlier try may still reach the server, so its code stays until this one is confirmed.
        try Keychain.save(codes: [new.code] + Keychain.codes(for: account), for: account)
        unkept(true, account)
        try await change(remove: lost, swap: new.swap)
        try? people.remember(box: new.box)
        codeToKeep = new.code
        try Keychain.save(codes: [new.code], for: account)
        return true
    }

    private func change(add: [String] = [], remove: [String] = [], swap: Recovery.Swap? = nil) async throws {
        guard let account else { return }
        struct Input: Encodable { let list: String, swap: Recovery.Swap? }
        let now = try await loadKeys()
        let device = try myDevice()
        let mine = try Keys.change(account, now.list, pin: people[account]?.pin, by: device, add: add, remove: remove)
        let last = remove.contains(device.public)
        if last { leaving(true, account) }
        if mine.list != now.list {
            let _: Empty = try await API.call("PUT", "/v1/keys/list", token: token, body: Input(list: mine.list, swap: swap))
        } else if let swap {
            // Another device was quicker with the list, but the code still has to change.
            let _: Empty = try await API.call("PUT", "/v1/keys/sealed", token: token, body: swap)
        }
        try? remember(account, mine.pin)
        // It is done, even if looking at the result fails.
        if !last { _ = try? await loadKeys() }
    }

    /// The recovery code, if this device has it.
    func currentCode(_ now: MyKeys) -> String? {
        guard let account else { return nil }
        return Keychain.codes(for: account).lazy.compactMap {
            try? Keys.tryCode(account, now.list, pin: self.people[account]?.pin, code: $0, sealed: now.sealed)
        }.first
    }

    /// Takes a code from paper. Throws if it is not the current one.
    func keep(code: String) async throws {
        guard let account else { return }
        let now = try await loadKeys()
        let good = try Keys.tryCode(account, now.list, pin: people[account]?.pin, code: code, sealed: now.sealed)
        try Keychain.save(codes: [good], for: account)
    }

    func renewCode() async throws {
        if try await !remove(devices: []) { throw KeyError(word: "wrong_code") }
    }

    /// Survives a restart of the app, until the owner says that the code is written down.
    private func unkept(_ value: Bool, _ account: String) { UserDefaults.standard.set(value, forKey: "unkept:\(account)") }

    func codeIsKept() {
        codeToKeep = nil
        if let account { unkept(false, account) }
    }

    /// Everything is lost: asks to begin again with a new key.
    func startOver() async throws {
        guard let account else { return }
        let device = try myDevice()
        var begun = Keychain.start(for: account)
        if begun?.device != device.public {
            let new = UUID().uuidString.lowercased()
            let (mine, recovery) = try Keys.newPerson(new, on: device)
            begun = NewStart(account: new, device: device.public, list: mine.list, pin: mine.pin, recovery: recovery)
            try Keychain.save(begun, for: account)
        }
        guard let begun else { return }
        let _: MyKeys.Restart = try await API.call("POST", "/v1/restart", token: token, body: ["list": begun.list, "sealed": begun.recovery.sealed, "box": begun.recovery.box])
        try await loadKeys()
    }

    func finishStartingOver() async throws {
        let _: Empty = try await API.call("POST", "/v1/restart/finish", token: token)
        try await loadKeys()
    }

    func stopStartingOver() async throws {
        guard let account else { return }
        let _: Empty = try await API.call("DELETE", "/v1/restart", token: token)
        // If it had already taken effect, this puts it to use before it is thrown away.
        try await loadKeys()
        try? Keychain.save(nil as NewStart?, for: account)
    }

    /// The account goes in a week. Until then any of my devices can take it back.
    func askToDelete() async throws {
        let _: [String: Int64] = try await API.call("DELETE", "/v1/me", token: token)
        try await loadKeys()
    }

    /// Back from the page on which a member of Tachyon leaves. Whether they did only Tachyon knows.
    func recheckMember() async throws {
        guard let account else { return }
        do {
            let said: [String: Bool] = try await API.call("POST", "/v1/member/recheck", token: token)
            if said["left"] == true, self.account == account { end() }
        } catch let error as APIError where error.status == 401 {
            // The server was quicker, and has already ended this sign-in.
        }
    }

    func stay() async throws {
        let _: Empty = try await API.call("POST", "/v1/me/stay", token: token)
        try await loadKeys()
    }

    /// Before this device forgets everything: whether my history has it all.
    func everythingIsKept() async -> Talk.Kept {
        guard ready, online, let talk, let mine else { return .init(kept: false, handed: true) }
        return (try? await talk.keep(mine: mine.list, box: people.box)) ?? .init(kept: false, handed: true)
    }

    /// This device was let in, but nobody handed it my history, and perhaps nobody is left who could.
    func bringHistory(with code: String) async throws {
        guard let account else { return }
        struct Input: Encodable { let parcels: [String] }
        struct About: Decodable { let log: String }
        struct Parcel: Decodable { let about: String }
        let now = try await loadKeys()
        let good = try Keys.tryCode(account, now.list, pin: people[account]?.pin, code: code, sealed: now.sealed)
        let parcel = try Keys.passOn(account, now, pin: people[account]?.pin, to: myDevice(), code: good)
        let about = try JSONDecoder().decode(Parcel.self, from: Data(parcel.utf8)).about
        let log = try JSONDecoder().decode(About.self, from: Data(about.utf8)).log
        let _: Empty = try await API.call("PUT", "/v1/history/\(log)/parcels", token: token, body: Input(parcels: [parcel]))
        try? Keychain.save(codes: [good], for: account)
        try await sync()
    }

    func beginHistoryAnew() async throws {
        guard ready, online, let talk, let mine else { throw APIError(status: 0, text: "接続中です。少し待ってから、もう一度お試しください。") }
        try await talk.keepAnew(mine: mine.list)
        try await sync()
    }

    /// Adds a number, or moves to a new one. Takes the recovery code on this device.
    func add(login ticket: Ticket) async throws {
        guard let account else { return }
        let now = try await loadKeys()
        guard let code = currentCode(now) else { throw KeyError(word: "needs_code") }
        let signature = try Keys.swapLogin(account, now.list, pin: people[account]?.pin, code: code, sealed: now.sealed, ticket: ticket.ticket)
        let _: Empty = try await API.call("POST", "/v1/logins", token: token, body: ["ticket": ticket.ticket, "signature": signature])
        _ = try? await loadKeys()
    }

    // MARK: Whom to trust

    private static let changedMeanwhile = APIError(status: 1, text: "確かめている間に、情報がまた変わりました。もう一度確かめてください。")

    /// Compares every list and whom each chat is with from the server with what this device remembers.
    private func check(_ home: Home) throws {
        guard home.me.handle == session?.user.handle else { throw KeyError(word: "bad_list") }
        // Said twice in different ways, only one of the two would be compared.
        var said: [String: User] = [:]
        for user in [home.me] + home.friends + home.requests + home.joined + home.rooms.flatMap(\.members) {
            guard said.updateValue(user, forKey: user.id).map({ $0 == user }) ?? true else { throw KeyError(word: "bad_list") }
        }
        guard Set(home.rooms.map(\.id)).count == home.rooms.count else { throw KeyError(word: "bad_list") }
        let users = Dictionary((home.friends + home.rooms.flatMap(\.members)).map { ($0.id, $0) }) { a, _ in a }.filter { $0.key != home.me.id }
        if people.damaged { try people.startAgain(unsure: Set(users.keys).union([home.me.id])) }
        for (id, user) in users {
            if let successor = home.closed?[id] {
                // Without an ID or a name of their own there is nothing left to compare but the key.
                (doubts[id], checked[id]) = (.closed(begunAnew: successor != nil), nil)
                // The server may say this of anybody and take it back, so nothing new is learned here.
                if let known = people[id], !people.unsure.contains(id), let list = home.lists[id] {
                    if let now = try? Keys.check(id, list, pin: known.pin) { try remember(id, now.pin) } else { doubts[id] = .mismatch }
                }
                continue
            }
            if user.handle == home.me.handle || people.contradicts(id, user.handle) {
                // Somebody new with an ID that I know may have begun anew, and I accepted them on
                // another device. Only I can tell.
                let anew = user.handle != home.me.handle && isAnew(user)
                (doubts[id], checked[id]) = (anew ? home.lists[id].map { .newKey($0) } ?? .mismatch : .mismatch, nil)
                continue
            }
            guard let list = home.lists[id] else { (doubts[id], checked[id]) = (.mismatch, nil); continue }
            let mark = "\(user.handle)\n\(user.name)\n\(list)"
            if checked[id] == mark { continue }
            do {
                let now = try Keys.check(id, list, pin: people[id]?.pin)
                // A bot has one device for good. And its key is known from its screen, never from
                // the server: read here, or on another device of mine.
                if user.isBot, now.active.count != 1 || !now.removed.isEmpty { throw KeyError(word: "bad_list") }
                let told = people.told?[id]?.person
                let isTold = user.isBot && told == now.pin.person
                // My other devices know better than the server who somebody is that is new here.
                if people[id] == nil, user.isBot || told != nil, told != now.pin.person { throw KeyError(word: "changed") }
                let unknown = people.lost == true && people[id] == nil && !vouched.contains(id)
                // I have compared exactly this key on another device, and only here they are new.
                let compared = people.told?[id].map { $0.count > 0 && $0.person == now.pin.person } == true
                if !isTold, unknown || people.unsure.contains(id) || isUnlisted(id) && !compared { throw KeyError(word: "changed") }
                if let before = people[id]?.name, before != user.name {
                    try remember(id, now.pin, settles: isTold)
                    doubts[id] = .renamed(before)
                } else {
                    try remember(id, now.pin, as: user, settles: isTold)
                    doubts[id] = nil
                }
            } catch {
                doubts[id] = (error as? KeyError)?.word == "changed" ? .newKey(list) : .mismatch
            }
            checked[id] = mark
        }
        namedDesk = nil
        for room in home.rooms {
            let now = room.members.map(\.id).sorted()
            let others = room.members.filter { $0.id != home.me.id }
            let fits = switch room.kind {
            // The server names the chats between two people, and devices name groups. So neither
            // can be passed off as the other.
            case "direct": room.id.contains("-") && others.count == 1 && (people.rooms[room.id] ?? now) == now
            case "secretary": !room.id.contains("-") && others.isEmpty && (people.desk ?? room.id) == room.id
            // Who is in a group is not for the server to say.
            default: !room.id.contains("-") && room.id != people.desk
            }
            strangers[room.id] = fits && others.count == room.members.count - 1 ? nil : .broken
            if fits, room.kind == "direct" { try people.remember(room: room.id, now) }
            if fits, room.kind == "secretary" { namedDesk = room.id }
        }
    }

    /// Nothing is sent to this chat until this is settled.
    func stop(in room: Room) -> Stop? {
        if let stop = strangers[room.id] { return stop }
        if let chat = chats[room.id], synced {
            if room.isSecretary {
                if (chat.people + chat.ask).contains(where: { $0 != me?.id }) { return .broken }
                // Only a device of mine that is gone was in there.
                if !chat.ask.isEmpty { return chat.own ? .another(chat.ask.map { user($0) }) : .broken }
                if !chat.inside { return .starting }
            } else if room.kind == "direct" {
                if !Set(chat.people + chat.ask).isSubset(of: room.members.map(\.id)) { return .broken }
            } else if !chat.ask.isEmpty {
                let who = chat.ask.map { user($0) }
                return chat.own ? .another(who) : .invited(who)
            }
            if room.kind == "group", !chat.inside {
                return listed.contains { $0.id == room.id } ? .starting : .out
            }
        }
        return room.members.lazy.compactMap { user -> Stop? in
            guard user.id != self.me?.id, let doubt = self.doubts[user.id] else { return nil }
            // A device in the group takes them out in a moment.
            if case .closed = doubt, room.kind == "group" { return nil }
            return .person(user, doubt)
        }.first
    }

    private func trust(_ roomId: String) throws {
        // What is on screen may be from last time.
        guard ready else { throw APIError(status: 0, text: "接続中です。少し待ってから、もう一度お試しください。") }
        guard let room = room(roomId) else { throw APIError(status: 1, text: "このトークは見つかりません。") }
        guard let stop = stop(in: room) else { return }
        let text = switch stop {
        case .person(let user, .closed): user.isBot ? "このボットは削除されました。" : "\(user.name)さんは、このアカウントを使わなくなりました。"
        case .person(let user, _) where user.isBot: "\(user.name)を確かめるまで、このトークには送れません。"
        case .person(let user, _): "\(user.name)さんを確かめるまで、このトークには送れません。"
        case .invited, .another: "参加している人を確かめるまで、このトークには送れません。"
        case .starting: "このトークの準備をしています。少し待ってから、もう一度お試しください。"
        case .out: "このトークには、もう参加していません。"
        case .broken: "このトークの情報が食い違っているため、送れません。"
        }
        throw APIError(status: 1, text: text)
    }

    /// The owner checked what `stop` says by another way. Refused if it says something else by now.
    func accept(_ stop: Stop, in room: Room) async {
        await attempt {
            guard let now = self.room(room.id), self.stop(in: now) == stop else { throw Self.changedMeanwhile }
            switch stop {
            case .person(let user, .newKey(let list)):
                let pin = try Keys.check(user.id, list, pin: nil).pin
                if self.isAnew(user) { for old in try self.people.free(user.handle, for: user.id) { self.checked[old] = nil } }
                if let before = self.people[user.id]?.name, before != user.name {
                    // Only the key was asked about so far.
                    try self.remember(user.id, pin, compared: true, settles: true)
                    self.doubts[user.id] = .renamed(before)
                } else {
                    try self.remember(user.id, pin, compared: true, as: user, settles: true)
                    self.doubts[user.id] = nil
                }
            case .person(let user, .renamed):
                guard let pin = self.people[user.id]?.pin else { break }
                try self.remember(user.id, pin, as: user)
                self.doubts[user.id] = nil
            case .person, .broken, .invited, .another, .starting, .out: break
            }
        }
        await syncSoon()
        await flush()
    }

    /// Goes into a chat with people I was asked about, or says no.
    func decide(_ asked: [User], in room: Room, yes: Bool) async {
        await attempt {
            guard let talk, [.invited(asked), .another(asked)].contains(stop(in: room)) else { throw Self.changedMeanwhile }
            if yes { try people.choose(asked.map(\.id).filter { id in friends.contains { $0.id == id } }) }
            try await talk.decide(room.id, who: asked.map(\.id), yes: yes)
            try await reload()
        }
        // Perhaps somebody else came in meanwhile, who has to be looked at too.
        await syncSoon()
        await flush()
    }

    /// To compare with the number on their own screen.
    func number(of user: User, _ list: String) -> String? { try? Keys.check(user.id, list, pin: nil).number }

    /// True once I have read this person's code from their own screen.
    func hasMet(_ id: String) -> Bool { people[id]?.met == true && doubts[id] == nil }

    /// Goes behind the # in my link and QR code.
    var myFingerprint: String? { mine?.fingerprint }

    /// Compares what the server says about someone with their code, if there is one, and with
    /// what this device knows. Returns the key that the code vouched for.
    private func verify(_ user: User, _ list: String?, code: Invite.Code?) throws -> Pin? {
        let known = people[user.id]
        guard user.id != account else { return nil }
        let wrong = APIError(status: 1, text: "この人について、サーバーから届いた情報が食い違っています。相手に、新しい QR コードを見せてもらってください。")
        let met = code?.inPerson == true && code?.fingerprint != nil
        // Their own screen settles whose ID it is, once the key behind it is checked below.
        let clash = people.contradicts(user.id, user.handle)
        if user.handle == me?.handle || (clash && (!met || (known?.handle ?? user.handle) != user.handle)) { throw wrong }
        guard known != nil || code?.fingerprint != nil else { return nil }
        guard !user.isBot, let list, let theirs = try? Keys.check(user.id, list, pin: nil) else { throw wrong }
        // The code came from them, the list from the server. They must be about the same key.
        if let expected = code?.fingerprint, theirs.fingerprint != expected { throw wrong }
        do { _ = try Keys.check(user.id, list, pin: known?.pin) } catch let error as KeyError {
            guard error.word == "changed" else { throw wrong }
            // Only their own screen settles a new key. A link may have been swapped on its way.
            guard met else {
                throw APIError(status: 1, text: "\(user.name)さんの設定が、前と変わっています。会って QR コードを読み取るか、トークの画面で確かめてください。")
            }
        }
        if !met, let before = known?.name, before != user.name {
            throw APIError(status: 1, text: "前は「\(before)」という名前だった人です。会って QR コードを読み取るか、トークの画面で確かめてください。")
        }
        guard code?.fingerprint != nil else { return nil }
        if !met, people.unsure.contains(user.id) { return nil }
        // Only looked at so far. It is remembered when I add them.
        if !met, people.lost == true, known == nil { return theirs.pin }
        if clash {
            for other in try people.free(user.handle, for: user.id) { (doubts[other], checked[other]) = (.mismatch, nil) }
        }
        try remember(user.id, theirs.pin, met: met ? true : nil, as: user, settles: true)
        (doubts[user.id], checked[user.id]) = (nil, nil)
        // What was waiting for this can go out now.
        if met { Task { await syncSoon(); await flush() } }
        return theirs.pin
    }

    // MARK: Loading

    /// Stays connected for as long as the surrounding task runs.
    func stayConnected() async {
        var wait = 1.0
        // Nothing goes out before this has looked at what has arrived.
        (online, brokenAt) = (false, .now)
        // What came with notifications is here already, also without a connection.
        if synced, talk?.isStopped == false { try? await reload() }
        while !Task.isCancelled, let token {
            do { try openVault() } catch {
                // Nothing may arrive or go out that cannot be kept.
                online = false
                if !storageFailed { self.error = error.localizedDescription }
                storageFailed = true
                try? await Task.sleep(for: .seconds(10))
                continue
            }
            let task = URLSession.shared.webSocketTask(with: API.request("/v1/ws", token: token))
            socket = task
            task.resume()
            await withTaskCancellationHandler {
                do {
                    // The server speaks first once events are being kept for this device.
                    _ = try await task.receive()
                    try await refresh()
                    online = true
                    try await sync()
                    storageFailed = false
                    Task { await registerPush() }
                    Task { await flush() }
                    wait = 1
                    while true {
                        if case .string(let text) = try await task.receive() { receive(text) }
                    }
                } catch {
                    // The sign-in is no longer valid, so trying again cannot help.
                    let status = (task.response as? HTTPURLResponse)?.statusCode
                    if status == 401, token == self.token { end() }
                    if let error = error as? APIError, error.status == 401, token == self.token { end() }
                    if status == 403 { _ = try? await loadKeys() }
                    if vault?.isDamaged == true {
                        startAgain()
                    } else if let error = error as? KeyError, error.word == "vault", !storageFailed {
                        storageFailed = true
                        self.error = error.localizedDescription
                    }
                    task.cancel()
                }
            } onCancel: {
                task.cancel()
            }
            // Another run may have taken over already.
            if socket === task {
                if online { brokenAt = .now }
                online = false
            }
            if Task.isCancelled || self.token == nil { break }
            try? await Task.sleep(for: .seconds(wait))
            wait = min(wait * 2, 20)
        }
    }

    func registerPush() async {
        #if os(iOS)
        if let token, !waiting { await Push.register(token) { self.token == token } }
        #endif
    }

    func refresh() async throws {
        guard let account, let token else { throw CancellationError() }
        homes.asked += 1
        let turn = homes.asked
        do {
            var tries = 0
            while true {
                let before = pinWrites
                let asked = Date.now
                let home: Home = try await API.call("GET", "/v1/home", token: token)
                guard account == self.account else { throw CancellationError() }
                guard home.me.id == account else { throw KeyError(word: "bad_list") }
                // One that was asked for later is already on screen.
                if turn < homes.used { return }
                tries += 1
                if before != pinWrites, tries < 3 { continue }
                homes.used = turn
                try check(home)
                lastHome = home
                loaded = true
                // Bots ask nobody. Such a request is made up.
                (me, friends, requests, joined) = (home.me, home.friends, home.requests.filter { !$0.isBot }, home.joined)
                // Live events can overtake this answer.
                let reads = Dictionary(uniqueKeysWithValues: listed.map { ($0.id, $0.reads) })
                listedAt = asked
                listed = home.rooms.map { room in
                    var room = room
                    room.reads.merge(reads[room.id] ?? [:]) { max($0, $1) }
                    return room
                }
                ready = true
                arrange()
                keepHome()
                break
            }
            // Someone may be at the door of my account.
            try await loadKeys()
        } catch let error as APIError where error.status == 401 {
            if token == self.token { end() }
            throw error
        } catch let error as APIError where error.status == 403 {
            // This device is not let in, whatever it thought.
            try await loadKeys()
            throw error
        }
    }

    /// Puts together the list of chats: what the server lists, with what only this device can read.
    private func arrange() {
        guard let me else { return }
        let before = Dictionary(uniqueKeysWithValues: rooms.map { ($0.id, $0) })
        // Only the names of friends and of people in chats are compared with what was known before.
        for user in requests + joined where people[user.id] == nil && seen[user.id] == nil { seen[user.id] = user }
        for user in listed.flatMap(\.members) + friends { seen[user.id] = user }
        var all: [Room] = []
        for var room in listed {
            let old = before[room.id]
            // Their new account has a chat of its own, under the same name.
            room.isEarlier = room.members.contains { $0.id != me.id && doubts[$0.id] == .closed(begunAnew: true) }
            if let chat = chats[room.id] {
                if chat.left, room.kind == "group" { continue }
                if room.kind == "group" {
                    // One that was never finished says nothing to anybody.
                    guard chat.inside || !chat.ask.isEmpty || chat.last != nil else { continue }
                    if chat.title == nil, chat.people == [me.id], chat.ask.isEmpty { continue }
                    room.title = chat.title ?? ""
                    room.members = chat.people.isEmpty ? (chat.ask.isEmpty ? old?.members ?? [me] : [me] + chat.ask.map { user($0) }) : chat.people.map { user($0) }
                }
                // What is said before I go in, only the server can count.
                if chat.inside || chat.ask.isEmpty { room.unread = chat.unread }
                room.lastMessage = chat.last
            } else {
                // Until this device has looked for itself, the list from last time stays.
                if room.kind == "group" {
                    guard !synced, let old else { continue }
                    (room.title, room.members) = (old.title, old.members)
                }
                (room.lastMessage, room.unread) = (old?.lastMessage, old?.unread ?? 0)
            }
            if let last = room.lastMessage, room.reads[me.id] ?? 0 >= last.seq { room.unread = 0 }
            all.append(room)
        }
        // Someone took me out. What was said until then stays.
        // The secretary's room is no group, also when the server does not mention it.
        for (id, chat) in chats where id != people.desk && !chat.left && chat.last != nil && !listed.contains(where: { $0.id == id }) {
            let old = before[id]?.members ?? []
            all.append(Room(id: id, kind: "group", title: chat.title ?? "", members: old.count > 1 ? old : [me] + chat.people.filter { $0 != me.id }.map { user($0) },
                            reads: [:], lastMessage: chat.last, unread: 0))
        }
        // Until this device has looked, it does not know whether they are gone.
        if !synced { all += rooms.filter { old in old.kind == "group" && !all.contains { $0.id == old.id } && !listed.contains { $0.id == old.id } } }
        let place = Dictionary(uniqueKeysWithValues: all.enumerated().map { ($1.id, $0) })
        rooms = all.sorted {
            // Someone is waiting for an answer.
            let (asks, others) = (chats[$0.id]?.ask.isEmpty == false, chats[$1.id]?.ask.isEmpty == false)
            if asks != others { return asks }
            let (a, b) = ($0.lastMessage?.createdAt ?? chats[$0.id]?.since ?? 0, $1.lastMessage?.createdAt ?? chats[$1.id]?.since ?? 0)
            return a == b ? place[$0.id]! < place[$1.id]! : a > b
        }
    }

    /// Someone who is or was in a chat. The server is only asked for the name.
    func user(_ id: String) -> User {
        if let me, me.id == id { return me }
        return seen[id] ?? rooms.lazy.flatMap(\.members).first { $0.id == id } ?? User(id: id, handle: "", name: "名前の分からない人", kind: "human")
    }

    // MARK: What this device keeps

    private func openVault() throws {
        guard let account, vault == nil else { return }
        let (vault, state, damaged) = try Vault.open(account)
        (self.vault, keptPlans, keptTasks) = (vault, state.plans, state.tasks)
        // Could not be read back from a damaged file, but is still known here.
        var lost = outgoing.filter { item in !state.outgoing.contains { $0.id == item.id } }
        if !damaged { lost = [] }
        for index in lost.indices {
            try? vault.queue(lost[index])
            try? vault.hold(lost[index].id)
            lost[index].held = true
        }
        // Whatever was typed since then is newer.
        // Before anything from the server is judged by it.
        ledger = state.ledger
        (savedDrafts, drafts) = (state.drafts, state.drafts.merging(drafts) { $1 })
        outgoing = state.outgoing + lost
        stickers = (try? vault.stickers()) ?? []
        maker.restore(talk: try? vault.work(.talk), set: try? vault.work(.set), self)
        if damaged { error = "この端末の控えが壊れていたか、なくなっていました。読めた分だけ残しましたが、これまでの会話、書きかけの文、送れていなかったメッセージに、欠けがあるかもしれません。" }
        if !loaded, let home = state.home.flatMap({ try? JSONDecoder().decode(Home.self, from: Data($0.utf8)) }), home.me.id == account {
            loaded = true
            (me, friends, requests, joined, rooms) = (home.me, home.friends, home.requests, home.joined, home.rooms)
            seen.merge((home.seen ?? []).map { ($0.id, $0) }) { new, _ in new }
            // So that they can be shown without their titles, or with them, before the server answers.
            if !damaged { Reminders.set(plans, tasks) }
        }
        for room in Set(messages.keys).union(openRoom.map { [$0] } ?? []) { show(room) }
    }

    /// The file turned out to be damaged. It is set aside already, so this begins a new one.
    private func startAgain() {
        talk?.stop()
        (vault, talk) = (nil, nil)
        (ready, synced, messages, chats) = (false, false, [:], [:])
        (thinking, queued) = (nil, [])
        try? openVault()
    }

    #if os(iOS)
    /// The server lists a group that I left until somebody has taken me out. There is nothing to read there.
    private func tidyNotices() async {
        guard synced, let me else { return }
        let places = listed.filter { chats[$0.id]?.left != true }.map { ($0.id, $0.reads[me.id] ?? 0) }
        let left = Set(chats.filter(\.value.left).map(\.key))
        await Push.tidy(rooms, Dictionary(uniqueKeysWithValues: places), left: left, asOf: listedAt)
    }
    #endif

    /// The home screen as it is now, for the next start without a connection.
    private func keepHome() {
        guard ready, let vault, let me else { return }
        let doubtful = Array(people.unsure.union(doubts.keys).union(strangers.keys))
        try? vault.keep(Home(me: me, friends: friends, requests: requests, joined: joined, rooms: rooms, lists: [:], seen: Array(seen.values), doubtful: doubtful))
    }

    private func saveSoon() {
        guard vault != nil, saving == nil else { return }
        saving = Task {
            try? await Task.sleep(for: .milliseconds(500))
            if !Task.isCancelled { saveNow() }
        }
    }

    /// Drafts and the home screen are saved a moment after they change, and at once when the app
    /// leaves the front.
    func saveNow() {
        saving?.cancel()
        saving = nil
        guard let vault else { return }
        for room in Set(drafts.keys).union(savedDrafts.keys) where drafts[room] != savedDrafts[room] {
            if (try? vault.draft(drafts[room] ?? "", in: room)) != nil { savedDrafts[room] = drafts[room] }
        }
        keepHome()
        checkVault()
    }

    /// Connecting again finds the damage and starts over.
    private func checkVault() {
        if vault?.isDamaged == true { socket?.cancel() }
    }

    /// Puts what the vault has on screen.
    private func show(_ roomId: String) {
        guard let vault else { return }
        guard let page = try? vault.page(roomId, limit: shown[roomId] ?? 50) else {
            return checkVault()
        }
        put(roomId, page)
    }

    private func put(_ roomId: String, _ page: (messages: [Message], more: Bool)) {
        messages[roomId] = page.messages
        // Nobody answers what was taken back meanwhile.
        if let about = replying[roomId], page.messages.contains(where: { $0.id == about.id && $0.kind == "unsent" }) { replying[roomId] = nil }
        if page.more { hasEarlier.insert(roomId) } else { hasEarlier.remove(roomId) }
    }

    func open(_ roomId: String?) {
        openRoom = roomId
        guard let roomId else { return }
        // Back to where I stopped reading, unless that is very far.
        if let unread = room(roomId)?.unread, unread > 30 { shown[roomId] = max(shown[roomId] ?? 50, min(unread, 500) + 20) }
        show(roomId)
        // Otherwise it is marked once everything new has arrived.
        if online, ready, !syncing { Task { await markRead(roomId) } }
    }

    func showEarlier(_ roomId: String) {
        shown[roomId, default: 50] += 100
        show(roomId)
    }

    /// Whether a message is on screen now, or could be brought there.
    func reach(_ seq: Int64, in roomId: String) -> Bool {
        if messages[roomId]?.contains(where: { $0.seq == seq }) == true { return true }
        guard let vault else { return false }
        guard let page = try? vault.page(roomId, limit: shown[roomId] ?? 50, from: seq) else {
            checkVault()
            return false
        }
        shown[roomId] = max(50, page.messages.count)
        put(roomId, page)
        return page.messages.contains { $0.seq == seq }
    }

    /// Looks on this device alone: the server cannot read any of it.
    func search(_ words: String) async -> [Hit] {
        guard let vault else { return [] }
        let without = desk.map { [$0.id] } ?? []
        guard let hits = await Task.detached(operation: { try? vault.search(words, without: without) }).value else {
            checkVault()
            return []
        }
        return hits.filter { room($0.roomId) != nil }
    }

    /// Everything that came while the app was closed is here.
    var isCaughtUp: Bool { synced && !catchingUp }

    /// Fetches everything new in all chats and opens it.
    private func sync() async throws {
        if syncing { syncAgain = true; return }
        syncing = true
        defer { syncing = false }
        var failed = false
        catchingUp = !synced
        defer { catchingUp = false }
        repeat {
            syncAgain = false
            let began = Date.now
            // If my own list is in doubt, this device cannot tell who is who.
            guard ready, let vault, let mine else { return }
            do {
                // The time in the background ran out, so that one is of no more use.
                if talk?.isStopped == true { talk = nil }
                if talk == nil {
                    let new = try await vault.talk(token: token, person: mine.pin.person, device: try myDevice().secret)
                    guard vault === self.vault else { throw CancellationError() }
                    talk = new
                }
                guard let talk else { return }
                let sure = friends.filter { !$0.isBot && doubts[$0.id] == nil }.map(\.id)
                let reads = myReads
                let compared = comparisons
                let state = try await talk.sync(Talk.Known(
                    friends: sure.filter { people.chosen?.contains($0) == true }, mine: mine.list, direct: partners.filter { doubts[$0.value] == nil },
                    pins: people.known.mapValues(\.pin.person), sure: compared, reads: reads, now: Date.now.ms, box: people.box, desk: deskId, names: names))
                try take(state, from: vault)
                // It waits a little for its key before it goes on without the history.
                failed = state.problem == "server" || state.history == .waiting && state.problem == "wait"
                history = state.history
                try people.saw(box: state.codeN ?? 0)
                let before = people.told
                let wrong = try people.compare(state.keys ?? [:])
                // Also those who are new here. Nothing may wait for the server before this is done.
                let new = (people.told ?? [:]).filter { people[$0.key] == nil && before?[$0.key] != $0.value }.map(\.key)
                // And those that I have compared on another device: they may be written to after all.
                let settled = comparisons.filter { compared[$0.key] != $0.value }.map(\.key) + compared.keys.filter { comparisons[$0] == nil }
                for id in wrong + new + settled { checked[id] = nil }
                if !(wrong + new + settled).isEmpty, let lastHome { try check(lastHome) }
                if comparisons != compared { syncAgain = true }
                await silenceLeft()
                guard vault === self.vault else { throw CancellationError() }
                // The device that has added it may not have written its key down yet, and nobody rings for that.
                failed = failed || friends.contains { $0.isBot && people[$0.id] == nil }
                // Read on another device meanwhile.
                if reads != myReads { try await reload() }
                #if os(iOS)
                // Only now does this device know what is there and what was read.
                await tidyNotices()
                guard vault === self.vault else { throw CancellationError() }
                if !failed { PhoneCalls.shared.caughtUp(asOf: began) }
                #endif
            } catch {
                if vault === self.vault, (error as? KeyError)?.word == "unreadable" { vault.isUnreadable() }
                // Whoever asked for another round was told that it would come. Connecting again does that.
                if syncAgain {
                    syncAgain = false
                    socket?.cancel()
                }
                throw vault === self.vault ? error : CancellationError()
            }
        } while syncAgain
        // What waited for somebody's key need not wait for its next try.
        if !waitingFor.isEmpty { Task { await flush() } }
        looking.task?.cancel()
        guard failed else { return looking = (nil, 5) }
        let wait = looking.wait
        looking = (Task {
            try? await Task.sleep(for: .seconds(wait))
            if !Task.isCancelled { await syncSoon() }
        }, min(wait * 2, 60))
    }

    /// The server goes on counting me in a group until somebody else has taken me out.
    private func silenceLeft() async {
        for room in listed where room.kind == "group" && room.muted != true && chats[room.id]?.left == true { try? await mute(room.id, true) }
    }

    func mute(_ id: String, _ yes: Bool) async throws {
        let _: Empty = try await API.call(yes ? "PUT" : "DELETE", "/v1/rooms/\(id)/mute", token: token)
        if let index = listed.firstIndex(where: { $0.id == id }) { listed[index].muted = yes }
        arrange()
        saveSoon()
    }

    /// The other one in every chat between two people.
    private var partners: [String: String] {
        Dictionary(uniqueKeysWithValues: listed.compactMap { room in
            guard room.kind == "direct", strangers[room.id] == nil, let other = room.members.first(where: { $0.id != me?.id }) else { return nil }
            return (room.id, other.id)
        })
    }

    private var myReads: [String: Int64] {
        Dictionary(uniqueKeysWithValues: listed.map { ($0.id, $0.reads[me?.id ?? ""] ?? 0) })
    }

    /// The same without asking the server.
    private func reload() async throws {
        guard let talk, let vault else { throw CancellationError() }
        try take(try await talk.overview(reads: myReads), from: vault)
    }

    private func take(_ state: Talk.State, from vault: Vault) throws {
        guard vault === self.vault else { throw CancellationError() }
        (chats, synced) = (state.rooms, true)
        if let new = state.ledger, new != ledger {
            let unlisted = { (l: Talk.Ledger?) in Set((l?.faults ?? []).filter { $0.kind == .person }.map(\.account)) }
            let changed = unlisted(ledger).symmetricDifference(unlisted(new))
            ledger = new
            for id in changed { checked[id] = nil }
            if !changed.isEmpty, let lastHome { try check(lastHome) }
        }
        // The server's word is not enough to remember it for good. This device has looked inside.
        if let namedDesk, people.desk == nil, let chat = chats[namedDesk], chat.inside, chat.people == [account], chat.ask.isEmpty, chat.title == nil {
            try people.remember(desk: namedDesk)
        }
        let waiting = try vault.outgoing()
        // Whichever way a request got out, also one whose connection broke while it was being sent.
        let arrived = outgoing.filter { item in item.roomId == deskId && !item.held && !waiting.contains { $0.id == item.id } }
        if waiting != outgoing { outgoing = waiting }
        for item in arrived {
            written[item.id] = item.createdAt
            Task { await answer(item.id) }
        }
        for room in Set(messages.keys).union(openRoom.map { [$0] } ?? []) { show(room) }
        arrange()
        Reminders.set(plans, tasks)
        // Where I want no notice, nothing rings either.
        Calls.shared.look(rooms.filter { $0.kind == "direct" && $0.muted != true && stop(in: $0) == nil }.compactMap { chats[$0.id]?.call }, self)
        saveSoon()
        if let openRoom { Task { await markRead(openRoom) } }
    }

    /// For what a live event announced. If it fails, connecting again catches up.
    private func syncSoon() async {
        do { try await sync() } catch is CancellationError {} catch { socket?.cancel() }
    }

    private func receive(_ text: String) {
        guard let event = try? API.decoder().decode(LiveEvent.self, from: Data(text.utf8)) else { return }
        switch event {
        case .envelope(let roomId):
            typing[roomId] = nil
            Task { await syncSoon() }
        case .read(let roomId, let userId, let seq):
            guard let index = listed.firstIndex(where: { $0.id == roomId }) else { return }
            listed[index].reads[userId] = max(seq, listed[index].reads[userId] ?? 0)
            arrange()
            // Read only in part, on another device.
            if userId == me?.id {
                Task {
                    if room(roomId)?.unread ?? 0 > 0 { try? await reload() }
                    #if os(iOS)
                    await tidyNotices()
                    #endif
                }
            }
            saveSoon()
        case .typing(let roomId, let userId):
            guard let room = room(roomId) else { return }
            guard !room.isSecretary else { return }
            let seconds: TimeInterval = 5
            let until = Date.now + seconds
            typing[roomId] = (userId, until)
            Task {
                try? await Task.sleep(for: .seconds(seconds))
                if typing[roomId]?.until == until { typing[roomId] = nil }
            }
        case .signal(let call, let bytes): Calls.shared.heard(call, bytes)
        case .refresh:
            Task {
                do { try await refresh() } catch is CancellationError { return } catch {
                    socket?.cancel()
                    return
                }
                await syncSoon()
                await flush()
            }
        }
    }

    // MARK: Talking

    /// What was typed, as an answer if it is one.
    func say(_ text: String, to roomId: String) {
        guard let about = replying[roomId] else { return _ = send(text, to: roomId) }
        guard let body = try? JSONEncoder().encode(NewReply(to: about.clientId, of: about.senderId, text: text)) else { return }
        if send(String(decoding: body, as: UTF8.self), kind: NewReply.kind, to: roomId) { replying[roomId] = nil }
    }

    /// `nil` takes the last one back.
    func react(_ emoji: String?, to message: Message) async {
        struct React: Encodable { let to: String, of: String, emoji: String? }
        await attempt { try await self.post("react", React(to: message.clientId, of: message.senderId, emoji: emoji), in: message.roomId) }
    }

    /// Erases it on every device that hears of it.
    func unsend(_ message: Message) async {
        await attempt {
            try await self.post("unsend", ["to": message.clientId], in: message.roomId)
            // Without its key nobody can open the picture any more. The server need not keep it either.
            if let file = message.file { let _: Empty? = try? await API.call("DELETE", "/v1/mls/rooms/\(message.roomId)/files/\(file)", token: self.token) }
        }
    }

    /// Kept on this device before anything else, so that it cannot get lost on the way.
    @discardableResult func send(_ body: String, kind: String = "", to roomId: String) -> Bool {
        if roomId == desk?.id, body.unicodeScalars.count > Self.mostAsked { error = Self.tooLong.text; return false }
        let item = Outgoing(id: UUID().uuidString, roomId: roomId, body: body, createdAt: Date.now.ms, kind: kind)
        do {
            try openVault()
            guard let vault else { throw KeyError(word: "vault") }
            try vault.queue(item)
        } catch {
            checkVault()
            self.error = error.localizedDescription
            return false
        }
        outgoing.append(item)
        if kind != Sticker.kind { (savedDrafts[roomId], drafts[roomId]) = (nil, nil) }
        Task { await flush() }
        Task { if await Reminders.askOnce() { await registerPush() } }
        return true
    }

    /// Whatever is being written stays there.
    func send(_ sticker: Sticker, to roomId: String) { send(sticker.body, kind: Sticker.kind, to: roomId) }

    var hasUnsent: Bool { !outgoing.isEmpty || drafts.values.contains { !$0.isEmpty } }

    func retry(_ item: Outgoing) {
        let new = Outgoing(id: UUID().uuidString, roomId: item.roomId, body: item.body, createdAt: Date.now.ms, kind: item.kind)
        guard let vault, let index = outgoing.firstIndex(where: { $0.id == item.id }) else { return }
        do { try vault.renew(item.id, as: new.id, at: new.createdAt) } catch {
            checkVault()
            return self.error = error.localizedDescription
        }
        outgoing[index] = new
        Task { await flush() }
    }

    func discard(_ item: Outgoing) {
        do {
            try vault?.discard(item.id)
            outgoing.removeAll { $0.id == item.id }
        } catch {
            checkVault()
            self.error = error.localizedDescription
        }
    }

    /// Leaves it to the person whether to send this. It may turn out to have arrived.
    private func hold(_ item: Outgoing) async {
        do {
            guard try await talk?.hold(item.id) != false else {
                // Too old to be asked about by itself, but it has a button.
                if item.roomId == deskId { written[item.id] = item.createdAt }
                return outgoing.removeAll { $0.id == item.id }
            }
        } catch {
            try? vault?.hold(item.id)
            checkVault()
        }
        if let index = outgoing.firstIndex(where: { $0.id == item.id }) { outgoing[index].held = true }
    }

    /// Sends what is waiting, in order. The same id is used every time, so no message is ever
    /// stored twice, even if the app was killed before it heard the answer.
    private func flush(after wait: Double = 5) async {
        // Offline, nobody can tell which of these have arrived already.
        guard ready, online, synced, !flushing, let vault, let talk else { return }
        flushing = true
        defer {
            flushing = false
            // Signed in again meanwhile: the new queue asked in vain.
            if self.vault !== vault { Task { await flush() } }
        }
        // A chat that has to wait does not hold up the others.
        var stuck: Set<String> = []
        while let item = outgoing.first(where: { !$0.held && !stuck.contains($0.roomId) }) {
            if item.isOld {
                // It may have arrived. The next look will tell.
                if chats[item.roomId]?.behind == true { stuck.insert(item.roomId); continue }
                await hold(item)
                error = "時間がたったため、送っていないメッセージがあります。送るかどうかを選んでください。" + (waitingFor[item.roomId].map { "（\($0)）" } ?? "")
                continue
            }
            do {
                try trust(item.roomId)
                try await talk.send(item.id, item.body, kind: item.kind, to: item.roomId, with: partners[item.roomId], desk: item.roomId == deskId)
                guard vault === self.vault else { return }
                waitingFor[item.roomId] = nil
                if let other = partners[item.roomId] { try? people.choose([other]) }
                // This also asks about it, if it is for the secretary.
                try await reload()
                outgoing.removeAll { $0.id == item.id }
                // If this phone breaks now, nobody else has what I just wrote.
                if let mine { Task { _ = try? await talk.keep(mine: mine.list, box: people.box) } }
            } catch {
                guard vault === self.vault, !(error is CancellationError) else { return }
                if (error as? KeyError)?.word == "unreadable" {
                    vault.isUnreadable()
                    return checkVault()
                }
                let refused = (error as? APIError).map { $0.status == 1 || (400..<500).contains($0.status) && ![401, 408, 429].contains($0.status) }
                if refused == true || (error as? TalkError)?.passes == false {
                    await hold(item)
                    if (error as? TalkError)?.word == "changed" { try? await reload() }
                    self.error = error.localizedDescription
                    continue
                }
                // Not refused, only not delivered yet.
                if let why = error as? TalkError {
                    waitingFor[item.roomId] = switch why.word {
                    case "not_ready" where isWithBot(item.roomId), "wait" where isWithBot(item.roomId): "ボットが動くと送れます"
                    case "not_ready": "相手がアプリを開くと送れます"
                    case "unproven": "相手の鍵を確かめています"
                    case "wait": partners[item.roomId] == nil ? "トークの準備をしています" : "相手がアプリを開くと送れます"
                    default: nil
                    }
                    stuck.insert(item.roomId)
                    // Whom to ask about shows in the chat.
                    if ["ask", "changed"].contains(why.word) { try? await reload() }
                } else { break }
            }
        }
        guard outgoing.contains(where: { !$0.held }) else { return }
        retrying?.cancel()
        retrying = Task {
            try? await Task.sleep(for: .seconds(wait))
            if !Task.isCancelled { await flush(after: min(wait * 2, 60)) }
        }
    }

    func markRead(_ roomId: String) async {
        guard openRoom == roomId, let last = messages[roomId]?.last, let me, listed.contains(where: { $0.id == roomId }),
              (room(roomId)?.reads[me.id] ?? 0) < last.seq else { return }
        let _: Empty? = try? await API.call("POST", "/v1/rooms/\(roomId)/read", token: token, body: ["seq": last.seq])
    }

    func sayTyping(in roomId: String) {
        guard Date.now.timeIntervalSince(lastTyping) > 3 else { return }
        lastTyping = .now
        socket?.send(.string(#"{"type":"typing","room_id":"\#(roomId)"}"#)) { _ in }
    }

    // MARK: People

    func invite(renew: Bool) async throws -> Invite {
        try await API.call(renew ? "DELETE" : "GET", "/v1/invite", token: token)
    }

    func lookUp(_ source: Found.Source) async throws -> Found {
        struct Reply: Decodable { let user: User, status: Found.Status, list: String? }
        let path = switch source {
        case .id(let id): "/v1/users/\(id.addingPercentEncoding(withAllowedCharacters: .alphanumerics) ?? "")"
        case .invite(let code): "/v1/invites/\(code.id)"
        }
        let reply: Reply = try await API.call("GET", path, token: token)
        if case .id(let id) = source, reply.user.handle != id.trimmingCharacters(in: .whitespacesAndNewlines).drop(while: { $0 == "@" }).lowercased() {
            throw APIError(status: 1, text: "探した ID とは別の人の情報が届きました。安全のため、表示しません。")
        }
        let code: Invite.Code? = if case .invite(let code) = source { code } else { nil }
        return Found(source: source, user: reply.user, status: reply.status, pin: try verify(reply.user, reply.list, code: code))
    }

    /// True when we are friends now, false when the other person has to answer first.
    func add(_ found: Found) async throws -> Bool {
        try people.show(found.user)
        let reply: [String: String] = switch found.source {
        case .id: try await API.call("POST", "/v1/friends", token: token, body: ["handle": found.user.handle])
        case .invite(let code): try await API.call("POST", "/v1/invites/\(code.id)/accept", token: token)
        }
        vouched.insert(found.user.id)
        try people.choose([found.user.id])
        if people[found.user.id] == nil, let pin = found.pin { try remember(found.user.id, pin, as: found.user) }
        // An earlier refresh did not know yet that they are vouched for.
        checked[found.user.id] = nil
        try await refresh()
        return reply["status"] == "accepted"
    }

    func directRoom(with id: String) -> Room? {
        rooms.first { $0.kind == "direct" && $0.members.contains { $0.id == id } }
    }

    /// Someone else had this ID when I knew them, or somebody pretends to be them.
    func isAnew(_ user: User) -> Bool {
        people[user.id] == nil && people.handle(of: user.id) ?? user.handle == user.handle && people.contradicts(user.id, user.handle)
    }

    func accept(_ user: User) async {
        do { try people.show(user) } catch { return self.error = error.localizedDescription }
        vouched.insert(user.id)
        // I was asked whether it is them. Whoever had the ID before is in doubt from now on.
        if isAnew(user) { for old in (try? people.free(user.handle, for: user.id)) ?? [] { checked[old] = nil } }
        try? people.choose([user.id])
        await change("POST", "/v1/friends/\(user.id)/accept")
    }
    func remove(_ user: User) async throws {
        let _: Empty = try await API.call("DELETE", "/v1/friends/\(user.id)", token: token)
        try? people.choose([user.id], false)
        _ = try? await refresh()
    }

    // MARK: Bots

    var bots: [User] { friends.filter(\.isBot) }

    private func isWithBot(_ roomId: String) -> Bool { room(roomId)?.members.contains(where: \.isBot) == true }

    /// Lets in the bot whose screen I have read. Safe to repeat with the same code.
    /// Returns the chat with it.
    func addBot(_ code: String, name: String) async throws -> String? {
        guard ready, online, let me, let mine else { throw APIError(status: 0, text: "接続中です。少し待ってから、もう一度お試しください。") }
        let bot = try Keys.bot(code, for: me.id, person: mine.pin.person)
        // Known before the server says anything about it.
        try remember(bot.id, bot.list.pin, met: true, called: name, settles: true)
        struct Input: Encodable { let name: String, list: String, greeting: String }
        struct Reply: Decodable { let id: String }
        let reply: Reply = try await API.call("POST", "/v1/bots", token: token, body: Input(name: name, list: bot.list.list, greeting: bot.greeting))
        guard reply.id == bot.id else { throw KeyError(word: "bad_list") }
        checked[bot.id] = nil
        try await refresh()
        return rooms.first { $0.kind == "direct" && $0.members.contains { $0.id == bot.id } }?.id
    }

    func seen(_ user: User) async { await change("DELETE", "/v1/joined/\(user.id)") }

    // MARK: Groups

    /// Something in a chat that is on record for everyone there.
    private func act(_ work: (Talk) async throws -> Void) async throws {
        guard ready, online, let talk else { throw APIError(status: 0, text: "接続中です。少し待ってから、もう一度お試しください。") }
        do { try await work(talk) } catch let error as TalkError where error.word == "not_ready" {
            throw APIError(status: 1, text: "まだこのアプリを新しくしていない人がいます。その人がアプリを開いてから、もう一度お試しください。")
        }
        try await refresh()
        try await sync()
    }

    // MARK: Polls and plans

    /// From today on, in all chats I am in.
    var plans: [Plan] {
        let today = Calendar.current.startOfDay(for: .now)
        return rooms.flatMap { room in
            stop(in: room) == .out ? [] : ((synced ? chats[room.id]?.plans : keptPlans[room.id]) ?? []).compactMap { card in
                card.date.flatMap { $0 >= today ? Plan(room: room.id, card: card, date: $0) : nil }
            }
        }
        .sorted { ($0.date, $0.id) < ($1.date, $1.id) }
    }

    /// `tries`: a new id for each time that 送信 was tapped, this time included.
    func postPoll(_ title: String, options: [String], in room: String, tries: [String]) async throws {
        struct Poll: Encodable { let title: String, options: [String] }
        try await post("poll", Poll(title: title, options: options), in: room, tries: tries)
    }

    func postPlan(_ title: String, at date: Date, in room: String, tries: [String]) async throws {
        struct New: Encodable { let title: String, at: Int64 }
        try await post("plan", New(title: title, at: date.ms), in: room, tries: tries)
        await Reminders.ask()
    }

    /// Changes a plan, or turns a poll into one.
    func setPlan(_ card: Card, title: String, at date: Date, in room: String, tries: [String]) async throws {
        struct Change: Encodable { let card: String, title: String, at: Int64 }
        try await post("plan_set", Change(card: card.id, title: title, at: date.ms), in: room, tries: tries)
        await Reminders.ask()
    }

    func vote(_ choice: Int?, on card: Card, in room: String) async {
        struct Vote: Encodable { let card: String, choice: Int? }
        await attempt { try await self.post("vote", Vote(card: card.id, choice: choice), in: room) }
    }

    func cancel(_ card: Card, in room: String) async {
        await attempt { try await self.post("card_cancel", ["card": card.id], in: room) }
    }

    /// An error means that it has not gone out and will not either, or that this is not known yet.
    private func post(_ kind: String, _ what: some Encodable, in room: String, tries: [String] = [UUID().uuidString]) async throws {
        // The same words for the same thing, to recognise it when it is tried again.
        let encoder = JSONEncoder()
        encoder.outputFormatting = .sortedKeys
        try await post(kind, text: String(decoding: try encoder.encode(what), as: UTF8.self), in: room, tries: tries)
    }

    /// That a call begins, or how it ended. The same `id` again is the same message.
    func sayCall(_ kind: String, _ id: String, _ text: String, in room: String) async throws { try await post(kind, text: text, in: room, tries: [id]) }

    private func post(_ kind: String, text: String, in room: String, tries: [String]) async throws {
        try trust(room)
        guard online, let talk, let vault else { throw APIError(status: 0, text: "接続中です。少し待ってから、もう一度お試しください。") }
        try await talk.send(tries[tries.count - 1], text, kind: kind, to: room, with: partners[room], tried: tries.dropLast(), desk: room == deskId)
        guard vault === self.vault else { return }
        if let mine { Task { _ = try? await talk.keep(mine: mine.list, box: people.box) } }
        if let other = partners[room] { try? people.choose([other]) }
        // It is out, whatever happens now.
        try? await reload()
    }

    // MARK: Photos

    func send(_ picture: Picture, to room: String) {
        photos.append(SendingPhoto(roomId: room, picture: picture))
        Task { await sendPhotos() }
    }

    func retry(_ item: SendingPhoto) {
        change(item.id) { $0.held = false }
        Task { await sendPhotos() }
    }

    func discard(_ item: SendingPhoto) {
        guard let last = photos.first(where: { $0.id == item.id }) else { return }
        photos.removeAll { $0.id == item.id }
        Task { await takeBack(last) }
    }

    /// Nobody will ever ask for its file. Once its message was tried, that may have arrived after all, and then it is needed.
    private func takeBack(_ item: SendingPhoto) async {
        guard let sealed = item.sealed, item.tries.isEmpty else { return }
        let _: Empty? = try? await API.call("DELETE", "/v1/mls/rooms/\(item.roomId)/files/\(sealed.photo.file)", token: token)
    }

    private func change(_ id: String, _ work: (inout SendingPhoto) -> Void) {
        if let at = photos.firstIndex(where: { $0.id == id }) { work(&photos[at]) }
    }

    /// One after another, in the order they were chosen.
    private func sendPhotos() async {
        guard !sendingPhotos else { return }
        sendingPhotos = true
        defer { sendingPhotos = false }
        while let next = photos.first(where: { !$0.held }) {
            do { try await send(next) } catch {
                // Without a connection, the others would only fail as well.
                let isOffline = (error as? APIError)?.status == 0
                for item in photos where item.id == next.id || isOffline { change(item.id) { $0.held = true } }
                if !(error is CancellationError), photos.contains(where: { $0.id == next.id }) {
                    self.error = (error as? APIError)?.text ?? (error as? TalkError)?.localizedDescription ?? (next.title == nil ? "写真を送れませんでした。" : "スタンプを送れませんでした。")
                }
            }
        }
    }

    private func send(_ item: SendingPhoto) async throws {
        try trust(item.roomId)
        let sealed: Vault.Sealed
        if let known = item.sealed { sealed = known } else {
            sealed = try await Task.detached { try Vault.seal(item.picture.jpeg, width: item.picture.width, height: item.picture.height) }.value
            change(item.id) { $0.sealed = sealed }
        }
        if !item.isAtServer {
            try await API.upload(sealed.sealed, "/v1/mls/rooms/\(item.roomId)/files/\(sealed.photo.file)", token: token)
            change(item.id) { $0.isAtServer = true }
        }
        // Taken back, or signed out, in the meantime.
        guard photos.contains(where: { $0.id == item.id }) else {
            var gone = item
            gone.sealed = sealed
            return await takeBack(gone)
        }
        let tries = item.tries + [UUID().uuidString]
        change(item.id) { $0.tries = tries }
        await Task.detached { Photos.keep(sealed.sealed, as: sealed.photo.file) }.value
        if let title = item.title {
            struct Own: Encodable { let id = Sticker.own, title: String, picture: Photo }
            try await post(Sticker.kind, Own(title: title, picture: sealed.photo), in: item.roomId, tries: tries)
        } else {
            try await post("photo", sealed.photo, in: item.roomId, tries: tries)
        }
        photos.removeAll { $0.id == item.id }
    }

    // MARK: Stickers of my own

    private func kept<T>(_ work: (Vault) throws -> T) -> T? {
        do {
            guard let vault else { throw KeyError(word: "vault") }
            return try work(vault)
        } catch {
            checkVault()
            self.error = error.localizedDescription
            return nil
        }
    }

    func picture(of sticker: OwnSticker, plain: Bool = false) -> Data? { try? vault?.sticker(sticker.id, plain: plain) }

    /// `plain`: without the words, if that is known.
    @discardableResult func keep(_ title: String, picture: Data, plain: Data?) -> Bool {
        kept { vault throws -> Void in try vault.keep(sticker: title, picture: picture, plain: plain); stickers = try vault.stickers() } != nil
    }

    func drop(_ sticker: OwnSticker) { _ = kept { try $0.drop(sticker: sticker.id); stickers = try $0.stickers() } }

    func send(_ sticker: OwnSticker, to roomId: String) {
        guard let png = kept({ try $0.sticker(sticker.id, plain: false) }) ?? nil, let picture = Picture(sticker: png) else { return }
        photos.append(SendingPhoto(roomId: roomId, picture: picture, title: sticker.title))
        Task { await sendPhotos() }
    }

    /// One that I sent, perhaps with another phone.
    func keep(_ message: Message) async {
        guard let drawn = message.drawn else { return }
        await attempt {
            let png = try await Photos.jpeg(drawn.picture, room: message.roomId, token: self.token)
            if Drawing.decode(png) != nil { self.keep(drawn.title, picture: png, plain: nil) }
        }
    }

    func aboutStickers() async throws -> StickerMaker.About { try await API.call("GET", "/v1/stickers", token: token) }
    /// When it makes sense to hear of them. Only once.
    func askToNotify() async { if await Reminders.askOnce() { await registerPush() } }
    @discardableResult func keep(_ work: Vault.StickerWork, _ text: String?) -> Bool { kept { vault throws -> Void in try vault.keep(work, text) } != nil }
    func order(_ order: StickerSet.Asked) async throws { _ = try await API.fetch("/v1/stickers/sets", token: token, for: order) }
    func progress(of id: String) async throws -> StickerSet.Progress { try await API.call("GET", "/v1/stickers/sets/\(id)", token: token) }
    func fetchSticker(_ n: Int, of id: String) async throws -> Data { try await API.fetch("/v1/stickers/sets/\(id)/\(n)", token: token) }
    func clearSet(_ id: String) async throws { let _: Empty = try await API.call("DELETE", "/v1/stickers/sets/\(id)", token: token) }

    // MARK: The AI

    /// The most of one chat that is ever shown to it.
    nonisolated static let shownAtMost = 50
    /// And of all texts together, in characters. The server takes a little more.
    private nonisolated static let mostText = 40_000
    /// Of what the two of us said, and of one request.
    private nonisolated static let mostAsked = 15_000
    private nonisolated static let tooLong = APIError(status: 1, text: "文が長すぎます。1万5千文字までに分けて、もう一度お書きください。")

    /// The room with the secretary, which only my own devices are in.
    var desk: Room? { rooms.first { $0.isSecretary && $0.id == deskId } ?? rooms.first { $0.isSecretary } }
    private var deskId: String? { people.desk ?? namedDesk }
    /// What the server says it is, until this device has looked inside.
    @ObservationIgnored private var namedDesk: String?
    /// The request that this device is asking about right now.
    private(set) var thinking: String?
    /// Those that wait for it, with the chat that I chose for them.
    @ObservationIgnored private var queued: [(request: String, room: Room?)] = []
    /// What each chat was last told about, since the app started.
    @ObservationIgnored private var told: [String: [Line]] = [:]
    /// When I wrote those that had to wait for a connection. The room only knows when they arrived.
    @ObservationIgnored private var written: [String: Int64] = [:]
    /// Goes up when the person was asked whether this app may remind them.
    private(set) var remindersAsked = 0

    func name(ofRoom id: String) -> String { room(id)?.name(for: me?.id ?? "") ?? "なくなったトーク" }

    var tasks: [UserTask] { desk.flatMap { synced ? chats[$0.id]?.tasks : keptTasks[$0.id] } ?? [] }

    /// Ticks a task off. `false` takes that back, or takes on one that was only proposed.
    @discardableResult func finish(_ task: String, _ done: Bool = true) async -> Bool {
        struct Tick: Encodable { let task: String, done: Bool }
        var worked = false
        await attempt {
            guard let desk = self.desk else { return }
            try await self.post("task_done", Tick(task: task, done: done), in: desk.id)
            worked = true
        }
        return worked
    }

    private struct Line: Encodable, Hashable, Sendable {
        let me: Bool, who: String, at: Int64, offset: Int, text: String
        init(me: Bool, who: String = "", at: Int64, text: String) {
            (self.me, self.who, self.at, self.offset, self.text) = (me, who, at, Store.offset(at), text)
        }
    }

    /// How far the clock here runs ahead of UTC at that moment, in minutes.
    private nonisolated static func offset(_ at: Int64) -> Int {
        TimeZone.current.secondsFromGMT(for: Date(timeIntervalSince1970: Double(at) / 1000)) / 60
    }

    /// The newest ones that fit.
    private func fitting(_ lines: [Line], _ most: Int) -> [Line] {
        var left = most
        return lines.reversed().prefix { left -= $0.text.unicodeScalars.count + $0.who.unicodeScalars.count; return left >= 0 }.reversed()
    }

    private func newest(of room: Room) throws -> [Line] {
        guard let vault else { throw CancellationError() }
        let said = try vault.page(room.id, limit: 200).messages.filter { $0.isSaid && !$0.words.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }
        let lines = said.suffix(Self.shownAtMost).map { Line(me: $0.senderId == me?.id, who: user($0.senderId).name, at: $0.createdAt, text: $0.words) }
        let some = fitting(lines, Self.mostText)
        guard !some.isEmpty else { throw APIError(status: 1, text: lines.isEmpty ? "このトークには、渡せる会話がまだありません。" : "いちばん新しい発言が長すぎるため、AI に渡せません。") }
        return some
    }

    /// Everyone in the chat hears of it before anything goes out. If they cannot be told, nothing does.
    private func show(_ room: Room) async throws -> [Line] {
        guard online, synced, let vault else { throw APIError(status: 0, text: "接続中です。少し待ってから、もう一度お試しください。") }
        let lines = try newest(of: room)
        // Once is enough for exactly the same. Anything may have changed in what was said before.
        if told[room.id] != lines {
            try await post("shown", ["count": lines.count], in: room.id)
            guard vault === self.vault else { throw CancellationError() }
            told[room.id] = lines
        }
        return lines
    }

    /// Ideas for a reply, or the summary as the only item.
    func assist(_ what: AssistSheet.What, in room: Room) async throws -> [String] {
        struct Input: Encodable { let what: String, offset: Int, chat: [Line] }
        struct Reply: Decodable { let items: [String]?, text: String? }
        guard aiAllowed else { throw CancellationError() }
        let chat = try await show(room)
        // I may have changed my mind while the others were being told.
        guard aiAllowed else { throw CancellationError() }
        let reply: Reply = try await API.call("POST", "/v1/assist", token: token, body: Input(what: what == .replies ? "replies" : "summary", offset: Self.offset(Date.now.ms), chat: chat))
        return reply.items ?? [reply.text ?? ""]
    }

    /// Asks the secretary about something that I have written there. One after another, so that each
    /// is asked knowing what came of those before it.
    func answer(_ request: String, showing room: Room? = nil) async {
        guard aiAllowed else { return }
        guard thinking == nil else {
            if thinking != request, !queued.contains(where: { $0.request == request }) { queued.append((request, room)) }
            return
        }
        thinking = request
        let vault = self.vault
        var worked = false
        do {
            try await ask(request, showing: room)
            worked = true
        } catch {
            if vault === self.vault, !(error is CancellationError) { self.error = error.localizedDescription }
        }
        // Signed out meanwhile, and perhaps in again. Whatever waits now belongs to somebody else.
        guard vault === self.vault else { return }
        thinking = nil
        // Whatever went wrong would go wrong again. They all show a button now.
        if !worked { queued = [] }
        if !queued.isEmpty {
            let next = queued.removeFirst()
            await answer(next.request, showing: next.room)
        }
    }

    private func ask(_ request: String, showing room: Room?) async throws {
        struct Open: Encodable { let title: String, dueAt: Int64?, offset: Int? }
        struct Input: Encodable { let what = "desk", offset: Int, name: String, said: [Line], tasks: [Open], chat: [Line]?, first: String?, heard: Bool }
        struct New: Decodable { let title: String, due: String? }
        struct Reply: Decodable { let text: String, draft: String?, tasks: [New], done: [Int], wantsChat: Bool }
        // As it is kept in the room. The names are those that `vault::desk` reads.
        struct Kept: Encodable {
            struct New: Encodable { let title: String, due_at: Int64? }
            struct Used: Encodable { let room: String, count: Int }
            let to: String, text: String, draft: String?, tasks: [New], done: [String], wants_chat: Bool, used: Used?, heard: Bool
        }
        guard let desk, let me, let vault else { throw CancellationError() }
        // Everything that shows a button is within what is on screen.
        let page = try vault.page(desk.id, limit: max(200, (shown[desk.id] ?? 50) + 50)).messages
        guard let at = page.firstIndex(where: { $0.isText && $0.clientId == request }) else {
            throw APIError(status: 1, text: "この依頼は古いため、もう一度お書きください。")
        }
        func answers(to id: String) -> [Message] { page.filter { $0.answer?.to == id } }
        func words(_ a: Message.Answer) -> String {
            ([a.text] + (a.draft.map { ["（下書き）\($0)"] } ?? []) + a.tasks.map { "（\($0.state == .proposed ? "用事の候補" : "登録した用事")）\($0.title)" }).joined(separator: "\n")
        }
        // Another device was faster.
        if answers(to: request).contains(where: { room == nil || $0.answer?.wantsChat == false }) { return }
        guard page[at].body.unicodeScalars.count <= Self.mostAsked else { throw Self.tooLong }
        let mine = Line(me: true, at: min(page[at].createdAt, written[request] ?? .max), text: page[at].body)
        // Each with its answer behind it, wherever that stands. What has none yet is asked by itself.
        let pairs = page[..<at].filter(\.isText).map { ($0, answers(to: $0.clientId)) }.filter { !$0.1.isEmpty }
            // The one that was given last stands right before this request.
            .sorted { $0.1.last!.seq < $1.1.last!.seq }
        // What it said about a chat may repeat what others want. Only what I answer right away is
        // passed on, and then nothing that comes of it counts before I say so.
        let last = pairs.last?.1.last
        let isRecent = last.map { mine.at - $0.createdAt < 10 * 60_000 } ?? false
        let before = pairs.flatMap { m, said in
            [Line(me: true, at: min(m.createdAt, written[m.clientId] ?? .max), text: m.body)] + said.compactMap { a in
                a.answer.map { Line(me: false, at: a.createdAt, text: !$0.isFromChat || a.id == last?.id && isRecent ? words($0) : "（選んでもらったトークについて答えました）") }
            }
        }
        let said = fitting(before.suffix(30), Self.mostAsked - mine.text.unicodeScalars.count) + [mine]
        let heard = said.count > 1 && isRecent && last?.answer?.isFromChat == true
        let open = tasks.prefix(100)
        // Settled before showing anything to anybody.
        let chat: [Line]? = if let room { try await show(room) } else { nil }
        guard aiAllowed, vault === self.vault else { throw CancellationError() }
        let reply: Reply = try await API.call("POST", "/v1/assist", token: token, body: Input(
            offset: Self.offset(Date.now.ms), name: me.name, said: said, tasks: open.map { Open(title: $0.title, dueAt: $0.dueAt, offset: $0.dueAt.map(Self.offset)) },
            chat: chat, first: answers(to: request).last?.answer.map { String(words($0).prefix(4000)) }, heard: heard))
        // What others wrote must not make any task of mine go away.
        let done = chat == nil && !heard ? reply.done.compactMap { open.indices.contains($0) ? open[$0].id : nil } : []
        try await deliver(Kept(
            to: request, text: reply.text, draft: reply.draft, tasks: reply.tasks.map { .init(title: $0.title, due_at: $0.due.flatMap(Self.moment)) },
            done: done, wants_chat: reply.wantsChat, used: room.map { .init(room: $0.id, count: chat?.count ?? 0) }, heard: heard), in: desk.id, of: vault)
        if chat == nil, !heard, reply.tasks.contains(where: { $0.due != nil }) {
            Task {
                await Reminders.ask()
                remindersAsked += 1
            }
        }
    }

    /// The answer is here and was paid for, so a moment without a connection does not cost it.
    private func deliver(_ answer: some Encodable, in room: String, of vault: Vault) async throws {
        let end = Date.now + 120
        var tries: [String] = []
        while true {
            guard vault === self.vault else { throw CancellationError() }
            do {
                guard online, synced else { throw APIError(status: 0, text: "接続中です。少し待ってから、もう一度お試しください。") }
                tries.append(UUID().uuidString)
                return try await post("answer", answer, in: room, tries: tries)
            } catch {
                let passes = switch error {
                case let e as APIError: e.status == 0 || e.status >= 500 || [401, 408, 429].contains(e.status)
                case let e as TalkError: ["unsure", "wait"].contains(e.word)
                default: false
                }
                guard passes, Date.now < end else { throw error }
            }
            try await Task.sleep(for: .seconds(2))
        }
    }

    /// The time on the clock here. Only this device knows when that is.
    private nonisolated static func moment(_ due: String) -> Int64? {
        let format = DateFormatter()
        (format.locale, format.calendar, format.dateFormat) = (Locale(identifier: "en_US_POSIX"), Calendar(identifier: .gregorian), "yyyy-MM-dd'T'HH:mm")
        // Also when the clocks jump over that very hour.
        format.isLenient = true
        return format.date(from: due).map(\.ms).flatMap { $0 >= 0 ? $0 : nil }
    }

    /// Nothing was said to this request yet.
    func isUnanswered(_ message: Message) -> Bool {
        message.isText && message.senderId == me?.id && messages[message.roomId]?.contains { $0.answer?.to == message.clientId } == false
    }

    /// Whoever comes into a group reads what everybody writes there.
    private func areSure(_ members: [String]) throws {
        if members.contains(where: { doubts[$0] != nil || people.unsure.contains($0) }) { throw APIError(status: 1, text: "まだ確かめていない人がいます。その人とのトークを開いて、確かめてください。") }
    }

    /// Pass the same `id` when trying again, so that there is only one group.
    func createGroup(_ id: String, title: String, members: [String]) async throws {
        try areSure(members)
        try people.choose(members)
        try await act { try await $0.create(id, title: title, people: members) }
    }

    func rename(_ room: Room, to title: String) async throws {
        try trust(room.id)
        try await act { try await $0.send(UUID().uuidString, title, kind: "title", to: room.id, with: nil) }
    }

    func add(_ members: [String], to room: Room) async throws {
        try trust(room.id)
        try areSure(members)
        try people.choose(members)
        try await act { try await $0.change(room.id, add: members) }
    }

    func remove(_ user: User, from room: Room) async throws {
        // A doubt about them is a reason to take them out, not to keep them.
        if case .person(user, _) = stop(in: room) {} else { try trust(room.id) }
        try await act { try await $0.change(room.id, remove: [user.id]) }
    }

    /// Takes a group that I was removed from off this device.
    func forget(_ room: Room) async throws {
        guard let talk else { throw APIError(status: 0, text: "接続中です。少し待ってから、もう一度お試しください。") }
        try await talk.forget(room.id)
        drafts[room.id] = nil
        messages[room.id] = nil
        try await reload()
        // Now my other devices and the copy at the server.
        await syncSoon()
    }

    func leave(_ room: Room) async throws {
        try await act { try await $0.leave(room.id) }
        for item in outgoing where item.roomId == room.id { discard(item) }
        photos.removeAll { $0.roomId == room.id }
        drafts[room.id] = nil
    }

    /// Nothing but the chosen messages is shown to anybody.
    func report(_ user: User, in room: Room, reason: String, messages: [Message]) async throws {
        struct Shown: Encodable { let body: String, createdAt: Int64 }
        struct Input: Encodable { let userId: String, roomId: String, reason: String, messages: [Shown] }
        let _: Empty = try await API.call("POST", "/v1/reports", token: token, body: Input(
            userId: user.id, roomId: room.id, reason: reason, messages: messages.map { Shown(body: $0.words, createdAt: $0.createdAt) }))
    }

    /// What happened, for everything that is not something somebody wrote.
    func text(of message: Message, in room: Room) -> String {
        func name(_ id: String) -> String {
            let user = user(id)
            // Deleted accounts have no name of their own.
            return id == me?.id ? "あなた" : user.isBot || user.name == "退会した人" ? user.name : "\(user.name)さん"
        }
        // Nobody can tell who did it.
        func meanwhile(_ change: Message.Change) -> String {
            [(change.in, "加わりました"), (change.out, "いなくなりました")].filter { !$0.0.isEmpty }
                .map { "受け取れなかった間に、\($0.0.map(name).joined(separator: "、"))が\($0.1)" }.joined(separator: "\n")
        }
        let who = name(message.senderId)
        if let card = message.card { return "\(card.isPlan ? "予定" : "投票")\(card.cancelled ? "の取り消し" : "")：\(card.title)" }
        switch message.kind {
        case "": return message.body
        case "photo": return "写真"
        case Sticker.kind: return message.stickerWords
        case "unsent": return "\(who)がメッセージの送信を取り消しました"
        case "call": return message.call?.text(mine: message.senderId == me?.id) ?? "通話"
        case "shown":
            let count = (try? JSONDecoder().decode([String: Int].self, from: Data(message.body.utf8)))?["count"]
            return "\(who)が、このトークの会話\(count.map { "\($0)件" } ?? "")を AI に渡しました"
        case "title": return "\(who)がグループの名前を「\(message.body)」にしました"
        case "leave": return "\(who)が退出しました"
        case "added": return "\(who)があなたを追加しました" + (message.change.map { "\n" + meanwhile($0) } ?? "")
        case "people":
            guard let change = message.change else { return "" }
            if message.senderId.isEmpty { return meanwhile(change) }
            return [(change.in, "追加しました"), (change.out, "外しました")].filter { !$0.0.isEmpty }
                .map { "\(who)が\($0.0.map(name).joined(separator: "、"))を\($0.1)" }.joined(separator: "\n")
        case "gap":
            guard let hole = message.hole, hole.waits + hole.lost > 0 else { return "この間に、届かなかったメッセージがあります" }
            return [hole.waits > 0 ? "この間の\(hole.waits)件は、\(hole.from.map(name).joined(separator: "、"))が\(hole.from.allSatisfy { user($0).isBot } ? "動く" : "アプリを開く")と届きます" : nil,
                    hole.lost > 0 ? "\(hole.waits > 0 ? "" : "この間の")\(hole.lost)件は戻せません" : nil].compactMap { $0 }.joined(separator: "\n")
        default: return "新しいアプリで送られた内容です。アプリを更新すると見られます。"
        }
    }

    private func change(_ method: String, _ path: String) async {
        await attempt {
            let _: Empty = try await API.call(method, path, token: self.token)
            try await self.refresh()
        }
    }

    /// Shows what went wrong on the main screen. A sheet has to show it itself.
    func attempt(_ work: () async throws -> Void) async {
        do { try await work() } catch is CancellationError {} catch { self.error = error.localizedDescription }
    }
}

/// Not the name its owner gave it, which often contains their own.
@MainActor private var deviceName: String {
    #if os(iOS)
    UIDevice.current.model
    #else
    "Mac"
    #endif
}

private extension Date {
    var ms: Int64 { Int64(timeIntervalSince1970 * 1000) }
}

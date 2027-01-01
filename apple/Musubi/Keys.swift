import CKeys
import Foundation
import LocalAuthentication
import Security

/// What went wrong in the key library, in its own words.
struct KeyError: LocalizedError {
    let word: String
    var errorDescription: String? {
        switch word {
        case "bad_code": "復元コードに書きまちがいがあります。もう一度確かめてください。"
        case "wrong_code": "この復元コードは、今のアカウントのものではありません。作り直した新しいコードがないか確かめてください。"
        case "needs_code": "ログイン方法を変えるには、復元コードが必要です。"
        case "vault", "unreadable": "この端末に保存できませんでした。空き容量を確かめてください。"
        case "nothing_left": "このコードで開ける会話の控えが、サーバーにありません。"
        case "not_listed": "この端末は、まだ許可されていません。"
        case "changed", "old", "split", "bad_list": "サーバーから届いた端末の情報が、前と食い違っています。安全のため、操作を止めました。"
        default: "鍵の処理ができませんでした。"
        }
    }
}

/// My own list with what this device remembers of it, or anyone else's.
struct Listed: Sendable {
    let list: String
    let pin: Pin
    let fingerprint: String
    let active: [String]
    let removed: [String]

    /// Short enough to read out on the phone, long enough that nobody can make a key to match it.
    var number: String {
        stride(from: 0, to: 32, by: 8).map { at in
            let part = fingerprint.dropFirst(at).prefix(8)
            return String(format: "%05d", (Int(part, radix: 16) ?? 0) % 100_000)
        }.joined(separator: " ")
    }

    init(_ answer: [String: Any]) throws {
        guard let list = answer["list"] as? String, let pin = Pin(answer["pin"]), let mark = answer["fingerprint"] as? String,
              let active = answer["active"] as? [String], let removed = answer["removed"] as? [String] else { throw KeyError(word: "") }
        (self.list, self.pin, self.fingerprint, self.active, self.removed) = (list, pin, mark, active, removed)
    }
}

/// Remembered about each person, to notice when the server shows another key or an older list.
struct Pin: Codable, Hashable, Sendable {
    let person: String
    let version: Int
    let mark: String

    init?(_ value: Any?) {
        guard let v = value as? [String: Any], let person = v["person"] as? String, let version = v["version"] as? Int,
              let mark = v["mark"] as? String else { return nil }
        (self.person, self.version, self.mark) = (person, version, mark)
    }

    var json: [String: Any] { ["person": person, "version": version, "mark": mark] }
}

struct Recovery: Codable, Sendable {
    let code: String, sealed: String
    /// Where others can leave something that only the code opens.
    let box: String
    /// Set when it replaces an older package. Only the person's key can sign for that.
    var swap: Swap?

    struct Swap: Codable, Sendable { let sealed: String, old: String, signature: String, box: String }
}

/// A new account that has been asked for, in place of one that is lost. Kept until the server has it, because it cannot be made twice.
struct NewStart: Codable, Sendable { let account: String, device: String, list: String, pin: Pin, recovery: Recovery }

/// The Rust library that the server uses too. Nothing here is kept: every call gets what it needs.
enum Keys {
    struct Device: Codable, Sendable { let secret: String, `public`: String }

    private static func ask(_ op: String, _ fields: [String: Any?]) throws -> [String: Any] {
        var request = fields.compactMapValues { $0 }
        request["op"] = op
        let data = try JSONSerialization.data(withJSONObject: request)
        guard let answer = keys_call(String(decoding: data, as: UTF8.self)) else { throw KeyError(word: "") }
        defer { keys_free(answer) }
        guard let reply = try JSONSerialization.jsonObject(with: Data(String(cString: answer).utf8)) as? [String: Any] else { throw KeyError(word: "") }
        if let word = reply["error"] as? String { throw KeyError(word: word) }
        return reply
    }

    private static func recovery(_ answer: [String: Any]?) throws -> Recovery {
        guard let code = answer?["code"] as? String, let sealed = answer?["sealed"] as? String, let box = answer?["box"] as? String else { throw KeyError(word: "") }
        var made = Recovery(code: code, sealed: sealed, box: box)
        if let old = answer?["old"] as? String, let signature = answer?["signature"] as? String {
            made.swap = .init(sealed: sealed, old: old, signature: signature, box: box)
        }
        return made
    }

    static func newDevice() throws -> Device {
        let a = try ask("device", [:])
        guard let secret = a["secret"] as? String, let key = a["public"] as? String else { throw KeyError(word: "") }
        return Device(secret: secret, public: key)
    }

    static func newPerson(_ account: String, on device: Device) throws -> (Listed, Recovery) {
        let a = try ask("person", ["account": account, "device": device.secret])
        return (try Listed(a["mine"] as? [String: Any] ?? [:]), try recovery(a["recovery"] as? [String: Any]))
    }

    static func signature(_ device: Device, ticket: String) throws -> String {
        try ask("sign_in", ["device": device.secret, "ticket": ticket])["signature"] as? String ?? ""
    }

    static func check(_ account: String, _ list: String, pin: Pin?) throws -> Listed {
        try Listed(ask("check", ["account": account, "list": list, "pin": pin?.json]))
    }

    static func change(_ account: String, _ list: String, pin: Pin?, by device: Device, add: [String] = [], remove: [String] = []) throws -> Listed {
        try Listed(ask("change", ["account": account, "list": list, "pin": pin?.json, "device": device.secret, "add": add, "remove": remove]))
    }

    /// Also returns what was left for the code, now sealed for this device.
    static func recover(_ account: String, _ now: MyKeys, pin: Pin?, on device: Device, code: String) throws -> (Listed, parcel: String?) {
        let parcel = now.codeParcel.flatMap { try? JSONSerialization.jsonObject(with: Data($0.utf8)) }
        let a = try ask("recover", ["account": account, "list": now.list, "pin": pin?.json, "device": device.secret, "code": code, "sealed": now.sealed, "parcel": parcel])
        let passed = (a["parcel"] as? [String: Any]).flatMap { try? JSONSerialization.data(withJSONObject: $0) }
        return (try Listed(a), passed.map { String(decoding: $0, as: UTF8.self) })
    }

    /// The key of my history, left for the code, now sealed for this device.
    static func passOn(_ account: String, _ now: MyKeys, pin: Pin?, to device: Device, code: String) throws -> String {
        guard let left = now.codeParcel, let parcel = try? JSONSerialization.jsonObject(with: Data(left.utf8)),
              let new = try ask("pass_on", ["account": account, "list": now.list, "pin": pin?.json, "device": device.secret, "code": code, "parcel": parcel])["parcel"] else { throw KeyError(word: "nothing_left") }
        return String(decoding: try JSONSerialization.data(withJSONObject: new), as: UTF8.self)
    }

    /// `atLeast`: the number of the newest box this device knows of. The server may say a higher one,
    /// made on another device just now, but not so high that no number is left after it.
    static func newCode(_ account: String, _ now: MyKeys, pin: Pin?, by device: Device, code: String, atLeast: Int) throws -> Recovery {
        try recovery(ask("new_code", ["account": account, "list": now.list, "pin": pin?.json, "code": code, "sealed": now.sealed, "device": device.secret, "n": max(min(now.codeN, atLeast + 100_000), atLeast)]))
    }

    /// For a code from before there were boxes.
    static func firstBox(_ account: String, _ now: MyKeys, pin: Pin?, by device: Device, code: String) throws -> String {
        try ask("box", ["account": account, "list": now.list, "pin": pin?.json, "code": code, "sealed": now.sealed, "device": device.secret])["box"] as? String ?? ""
    }

    /// What the server finds the account by. It does not tell the code.
    static func finder(_ code: String) throws -> String { try ask("finder", ["code": code])["finder"] as? String ?? "" }

    /// Allows this ticket's number to take the place of the old one.
    static func swapLogin(_ account: String, _ list: String, pin: Pin?, code: String, sealed: String, ticket: String) throws -> String {
        try ask("swap_login", ["account": account, "list": list, "pin": pin?.json, "code": code, "sealed": sealed, "ticket": ticket])["signature"] as? String ?? ""
    }

    /// Reads the code on a bot's screen. The greeting tells the bot who I am, and only it can open that.
    static func bot(_ code: String, for account: String, person: String) throws -> (id: String, list: Listed, greeting: String) {
        let a = try ask("bot", ["code": code, "account": account, "person": person])
        guard let id = a["account"] as? String, let greeting = a["greeting"] as? String else { throw KeyError(word: "") }
        return (id, try Listed(a["mine"] as? [String: Any] ?? [:]), greeting)
    }

    /// The code as it should be written, if it opens the package.
    static func tryCode(_ account: String, _ list: String, pin: Pin?, code: String, sealed: String) throws -> String {
        try ask("try_code", ["account": account, "list": list, "pin": pin?.json, "code": code, "sealed": sealed])["code"] as? String ?? code
    }
}

/// A device's own code, shown on a device that waits to be let in. A link, so that the camera of
/// the phone can read it too. It only leads to the question whether to add that device.
enum DeviceCode {
    static func text(_ key: String) -> String { "\(API.base.absoluteString)/d#\(key)" }
    static func key(in text: String) -> String? {
        text.trimmingCharacters(in: .whitespacesAndNewlines).wholeMatch(of: /(?:musubi-device:|https?:\/\/[^\/\s?#]+\/d#)([0-9a-f]{64})/).map { String($0.1) }
    }
}

/// The code that a bot shows until somebody has added it, alone or in a link. The secret in it is
/// behind the #, which never reaches the server.
enum BotCode {
    static func find(in text: String) -> String? {
        text.filter { !$0.isWhitespace }.uppercased()
            .wholeMatch(of: /(?:MUSUBI-BOT:|HTTPS?:\/\/[^\/?#]+\/B#)([0-9A-F]{320})/).map { "MUSUBI-BOT:\($0.1)" }
    }
}

/// A device or a bot whose link opened the app. Nothing is added before the owner agrees.
enum OpenedCode: Hashable, Sendable {
    case device(String), bot(String)

    init?(_ url: URL) {
        let text = url.absoluteString
        if let key = DeviceCode.key(in: text) { self = .device(key) } else if let code = BotCode.find(in: text) { self = .bot(code) } else { return nil }
    }
}

/// Face ID, Touch ID or the passcode. A device without any of them has nothing to ask for.
func confirmOwner(_ reason: String) async -> Bool {
    let context = LAContext()
    var problem: NSError?
    guard context.canEvaluatePolicy(.deviceOwnerAuthentication, error: &problem) else {
        return problem?.code == LAError.passcodeNotSet.rawValue
    }
    return (try? await context.evaluatePolicy(.deviceOwnerAuthentication, localizedReason: reason)) ?? false
}

enum Keychain {
    private static func query(_ name: String, synced: Bool) -> [CFString: Any] {
        [kSecClass: kSecClassGenericPassword, kSecAttrService: "com.quantumbox.neutrino", kSecAttrAccount: name, kSecAttrSynchronizable: synced]
    }

    // MARK: What the notification extension needs too

    /// The same where both can reach it, or nothing in a build without that.
    private static func shared(_ name: String) -> [CFString: Any]? {
        guard Shared.container != nil else { return nil }
        return query(name, synced: false).merging([kSecAttrService: "com.quantumbox.neutrino.shared", kSecAttrAccessGroup: Shared.group]) { $1 }
    }

    private static func find(_ item: [CFString: Any]) throws -> Data? {
        var (find, found) = (item, nil as CFTypeRef?)
        find[kSecReturnData] = true
        switch SecItemCopyMatching(find as CFDictionary, &found) {
        case errSecItemNotFound: return nil
        case errSecSuccess: return found as? Data ?? Data()
        default: throw KeyError(word: "keychain")
        }
    }

    /// Nothing only if there is surely nothing. Moves what an earlier version kept for the app alone.
    private static func readShared(_ name: String) throws -> Data? {
        guard let new = shared(name) else { return try find(query(name, synced: false)) }
        if let data = try find(new) { return data }
        let old = query(name, synced: false)
        guard let data = try find(old) else { return nil }
        // The old one goes only once the new one is surely there.
        if put(data, new), try find(new) == data { SecItemDelete(old as CFDictionary) }
        return data
    }

    @discardableResult private static func writeShared(_ name: String, _ data: Data?) -> Bool {
        let old = query(name, synced: false)
        guard let new = shared(name) else { return write(name, data) }
        guard let data else {
            // In this order, so that the old one cannot come back.
            SecItemDelete(old as CFDictionary)
            return SecItemDelete(new as CFDictionary) == errSecSuccess
        }
        guard put(data, new) else { return false }
        SecItemDelete(old as CFDictionary)
        return true
    }

    static func certainSession() throws -> Session? { try readShared("session").flatMap { try? JSONDecoder().decode(Session.self, from: $0) } }

    /// Opens what the server puts into notifications for this device.
    static func noteKey(create: Bool = false) throws -> Data {
        if let key = try readShared("notes") { return key }
        var bytes = [UInt8](repeating: 0, count: 32)
        guard create, SecRandomCopyBytes(kSecRandomDefault, bytes.count, &bytes) == errSecSuccess, writeShared("notes", Data(bytes)) else { throw KeyError(word: "keychain") }
        return Data(bytes)
    }
    static func forgetNoteKey() { writeShared("notes", nil) }

    private static func read(_ name: String, synced: Bool = false) -> Data? {
        var find = query(name, synced: synced)
        find[kSecReturnData] = true
        var item: CFTypeRef?
        return SecItemCopyMatching(find as CFDictionary, &item) == errSecSuccess ? item as? Data : nil
    }

    /// Nothing only if there is surely nothing. Needed wherever that leads to replacing or erasing.
    private static func certain<Item: Decodable>(_ name: String) throws -> Item? {
        var find = query(name, synced: false)
        find[kSecReturnData] = true
        var item: CFTypeRef?
        switch SecItemCopyMatching(find as CFDictionary, &item) {
        case errSecItemNotFound: return nil
        case errSecSuccess: return try JSONDecoder().decode(Item.self, from: item as? Data ?? Data())
        default: throw KeyError(word: "keychain")
        }
    }

    static func certainDevice(for account: String) throws -> Keys.Device? { try certain("device:\(account)") }
    static func certainLast() throws -> User? { try certain("last") }

    /// What opens the vault.
    static func lock(for account: String) throws -> Vault.Lock? { try readShared("vault:\(account)").map { try JSONDecoder().decode(Vault.Lock.self, from: $0) } }

    static func save(_ lock: Vault.Lock, for account: String) throws {
        if !writeShared("vault:\(account)", try JSONEncoder().encode(lock)) { throw KeyError(word: "vault") }
    }

    static func forgetLock(for account: String) { writeShared("vault:\(account)", nil) }

    @discardableResult private static func write(_ name: String, _ data: Data?, synced: Bool = false) -> Bool {
        let find = query(name, synced: synced)
        guard let data else { return SecItemDelete(find as CFDictionary) == errSecSuccess }
        return put(data, find, synced ? kSecAttrAccessibleAfterFirstUnlock : kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly)
    }

    private static func put(_ data: Data, _ find: [CFString: Any], _ access: CFString = kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly) -> Bool {
        // Changed in place, so that there is no moment without it.
        let new: [CFString: Any] = [kSecValueData: data, kSecAttrAccessible: access]
        let status = SecItemUpdate(find as CFDictionary, new as CFDictionary)
        guard status == errSecItemNotFound else { return status == errSecSuccess }
        return SecItemAdd(find.merging(new) { $1 } as CFDictionary, nil) == errSecSuccess
    }

    /// Who is signed in here. One item, so that its parts cannot come apart.
    static var session: Session? {
        get { try? certainSession() }
        set { writeShared("session", newValue.flatMap { try? JSONEncoder().encode($0) }) }
    }

    /// Not among the codes, which other devices share: it opens nothing until the wait is over.
    static func start(for account: String) -> NewStart? {
        read("start:\(account)").flatMap { try? JSONDecoder().decode(NewStart.self, from: $0) }
    }

    static func save(_ start: NewStart?, for account: String) throws {
        let saved = write("start:\(account)", try start.map { try JSONEncoder().encode($0) })
        if start != nil, !saved { throw KeyError(word: "keychain") }
    }

    /// This device's key for an account. It never leaves the device.
    static func device(for account: String) -> Keys.Device? {
        read("device:\(account)").flatMap { try? JSONDecoder().decode(Keys.Device.self, from: $0) }
    }

    static func save(_ device: Keys.Device?, for account: String) throws {
        let saved = write("device:\(account)", try device.map { try JSONEncoder().encode($0) })
        if device != nil, !saved { throw KeyError(word: "keychain") }
    }

    /// The keys this device had before the server showed lists that do not follow from the known
    /// one. Kept until the owner confirms such a list, in case it was made up.
    static func before(for account: String) -> [Keys.Device] {
        guard let data = read("device-before:\(account)") else { return [] }
        if let all = try? JSONDecoder().decode([Keys.Device].self, from: data) { return all }
        return (try? JSONDecoder().decode(Keys.Device.self, from: data)).map { [$0] } ?? []
    }

    static func save(before devices: [Keys.Device], for account: String) throws {
        let saved = write("device-before:\(account)", devices.isEmpty ? nil : try JSONEncoder().encode(devices))
        if !devices.isEmpty, !saved { throw KeyError(word: "keychain") }
    }

    /// Who was signed in when the server ended it, to notice if it leads somewhere else next time.
    static var last: User? {
        get { read("last").flatMap { try? JSONDecoder().decode(User.self, from: $0) } }
        set { write("last", newValue.flatMap { try? JSONEncoder().encode($0) }) }
    }

    /// Recovery codes that may be the current one, newest first. iCloud Keychain carries them to
    /// the owner's other Apple devices. Where that is not possible, they stay on this one.
    static func codes(for account: String) -> [String] {
        [true, false].flatMap { synced in
            read("recovery:\(account)", synced: synced).flatMap { try? JSONDecoder().decode([String].self, from: $0) } ?? []
        }
    }

    static func save(codes: [String], for account: String) throws {
        let data = try JSONEncoder().encode(codes)
        if write("recovery:\(account)", data, synced: true) {
            write("recovery:\(account)", nil)
        } else if !write("recovery:\(account)", data) {
            throw KeyError(word: "keychain")
        }
    }

    static func forgetLocalCode(for account: String) { write("recovery:\(account)", nil) }
}

/// What this device knows about people and chats, in one file per account. It stays out of
/// backups: an old copy would make every newer list look wrong.
struct People: Codable {
    /// The ID never changes. A second person with the same one is somebody else.
    /// The name is what chats show, so another one has to be confirmed.
    struct Known: Codable { var pin: Pin, met = false, handle: String? = nil, name: String? = nil, compared: Int? = nil
        /// Which comparison by the owner this key comes from, on whatever device. 0 if they never
        /// looked at it, on the other screen or by its number.
        var count: Int { compared ?? (met ? 1 : 0) }
    }
    private(set) var known: [String: Known] = [:]
    /// Whom each chat between two people is with, to notice when the server says otherwise.
    private(set) var rooms: [String: [String]] = [:]
    /// The room for me and the AI. An account has only one, ever, so the server cannot name another
    /// one later, nor say that this one is a chat with somebody.
    private(set) var desk: String?
    /// Friends that became so by something I did here. The server's word alone is not enough to let
    /// somebody bring me into groups without asking.
    private(set) var chosen: Set<String>?
    /// By which ID I looked for somebody or let them in. The server must not call them otherwise later.
    private(set) var shown: [String: String]?
    /// The keys that my devices know together. It outlives a start, so it is there before the server is.
    private(set) var told: [String: Talk.Told]?
    /// People whose record was lost here, until they are confirmed again.
    private(set) var unsure: Set<String> = []
    /// The file was damaged once, so someone without a record may be someone I knew.
    private(set) var lost: Bool?
    /// The file was there but could not be read.
    private(set) var damaged = false
    /// The newest box for my recovery code. Whatever the server shows, nothing goes into an older one.
    private(set) var box: String?
    /// The number of the newest box that this device has checked, whoever made it.
    private var boxSeen: Int?
    private var account = ""

    var boxNumber: Int {
        struct Box: Decodable { let n: Int }
        let own = box.flatMap { try? JSONDecoder().decode(Box.self, from: Data($0.utf8)) }?.n ?? 0
        return max(own, boxSeen ?? 0)
    }

    mutating func saw(box number: Int) throws {
        guard number > boxSeen ?? 0 else { return }
        boxSeen = number
        try save()
    }

    mutating func remember(box new: String) throws {
        box = new
        try save()
    }

    init(account: String = "") {
        self.account = account
        let file = Self.file(account)
        guard !account.isEmpty, FileManager.default.fileExists(atPath: file.path) else { return }
        if let data = try? Data(contentsOf: file), let saved = try? JSONDecoder().decode(People.self, from: data), saved.account == account {
            self = saved
        } else {
            damaged = true
        }
    }

    subscript(_ id: String) -> Known? { known[id] }

    /// The ID by which I know them, whatever the server says now.
    func handle(of id: String) -> String? { known[id]?.handle ?? shown?[id] }

    /// Before the server is asked to bring us together.
    mutating func show(_ user: User) throws {
        guard handle(of: user.id) == nil else { return }
        shown = (shown ?? [:]).merging([user.id: user.handle]) { $1 }
        try save()
    }

    /// True if this ID belongs to someone else I know, or this person had another one.
    func contradicts(_ id: String, _ handle: String) -> Bool {
        if let mine = self.handle(of: id), mine != handle { return true }
        return known.contains { $0.key != id && $0.value.handle == handle }
    }

    /// Only something the owner did or read `settles` a doubt, never news from the server.
    mutating func remember(_ id: String, _ pin: Pin, met: Bool? = nil, compared: Bool = false, as user: User? = nil, called name: String? = nil, settles: Bool = false) throws {
        var new = known[id] ?? Known(pin: pin)
        let count = new.count
        // Having met them says nothing about a different key.
        if new.pin.person != pin.person { (new.met, new.compared) = (false, nil) }
        new.pin = pin
        if let met { new.met = met }
        // The last comparison counts everywhere, also one that goes back to a key from before.
        if compared || met == true, new.count == 0 || told?[id].map({ $0.count >= new.count && $0.person != pin.person }) == true {
            let last = max(count, told?[id]?.count ?? 0)
            new.compared = last == .max ? last : last + 1
        }
        if let user { (new.handle, new.name) = (user.handle, user.name) }
        if let name { new.name = name }
        guard known[id]?.pin != new.pin || known[id]?.met != new.met || known[id]?.compared != new.compared || known[id]?.handle != new.handle || known[id]?.name != new.name || settles && unsure.contains(id) else { return }
        known[id] = new
        if settles { unsure.remove(id) }
        try save()
    }

    mutating func remember(room: String, _ members: [String]) throws {
        guard rooms[room] != members else { return }
        rooms[room] = members
        try save()
    }

    mutating func remember(desk room: String) throws {
        guard desk != room else { return }
        desk = room
        try save()
    }

    mutating func choose(_ ids: [String], _ yes: Bool = true) throws {
        let new = yes ? (chosen ?? []).union(ids) : (chosen ?? []).subtracting(ids)
        guard new != chosen ?? [] else { return }
        chosen = new
        try save()
    }

    /// The owner of this ID has shown their own screen. Whoever else was listed with it is in
    /// doubt, and returned.
    mutating func free(_ handle: String, for id: String) throws -> [String] {
        let others = known.filter { $0.key != id && $0.value.handle == handle }.map(\.key)
        for other in others {
            known[other]?.handle = nil
            shown?[other] = nil
            unsure.insert(other)
        }
        try save()
        return others
    }

    /// My other devices know these keys. This one may have had to take the server's word at first.
    /// Returns whom it was told something else about.
    mutating func compare(_ now: [String: Talk.Told]) throws -> [String] {
        let wrong = now.filter { id, key in
            guard let mine = known[id], !unsure.contains(id) else { return false }
            return mine.pin.person != key.person && key.count >= mine.count
        }.map(\.key)
        let all = (told ?? [:]).merging(now) { $1 }
        guard !wrong.isEmpty || all != told else { return [] }
        unsure.formUnion(wrong)
        told = all
        try save()
        return wrong
    }

    /// Goes on after a damaged file: these people have to be confirmed again.
    mutating func startAgain(unsure: Set<String>) throws {
        (damaged, lost, self.unsure) = (false, true, unsure.subtracting(known.keys))
        try save()
    }

    private func save() throws {
        guard !account.isEmpty else { throw KeyError(word: "") }
        var file = Self.file(account)
        try FileManager.default.createDirectory(at: file.deletingLastPathComponent(), withIntermediateDirectories: true)
        try JSONEncoder().encode(self).write(to: file, options: .atomic)
        var out = URLResourceValues()
        out.isExcludedFromBackup = true
        try file.setResourceValues(out)
    }

    private static func file(_ account: String) -> URL {
        .applicationSupportDirectory.appending(path: "Musubi/people-\(account).json")
    }
}

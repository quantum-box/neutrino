package dev.musubi.app

import android.os.Build
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import java.time.LocalDate
import java.time.LocalDateTime
import java.time.ZoneId
import java.util.UUID
import kotlin.coroutines.coroutineContext
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineExceptionHandler
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.delay
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive

/** Everything the app knows and does. Only used on the main thread. The Apple apps have the same in Store.swift. */
class Store {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main + CoroutineExceptionHandler { _, e -> android.util.Log.e("Store", "unexpected", e) })

    private var session by mutableStateOf(Secrets.certainSession())
    private fun set(new: Session?) { session = new; Secrets.session = new }
    val token: String? get() = session?.token
    /** Signed in, but no other device of mine has let this one in yet. */
    val waiting: Boolean get() = session?.active == false
    var me: User? by mutableStateOf(session?.user)
        private set
    /** True once the server has told what there is. */
    var loaded by mutableStateOf(false)
        private set
    /** The server ended the sign-in, not the person. */
    var wasEnded by mutableStateOf(false)
        private set
    var friends: List<User> by mutableStateOf(emptyList())
        private set
    var requests: List<User> by mutableStateOf(emptyList())
        private set
    /** Came in through my invite, and I have not looked at them yet. */
    var joined: List<User> by mutableStateOf(emptyList())
        private set
    var rooms: List<Room> by mutableStateOf(emptyList())
        private set
    /** Text typed but not sent, by room. */
    var drafts: Map<String, String> by mutableStateOf(emptyMap())
        private set
    fun draft(text: String, room: String) { drafts = if (text.isEmpty()) drafts - room else drafts + (room to text); saveSoon() }
    /** The newest messages of the chats that were opened. The vault has all of them. */
    var messages: Map<String, List<Message>> by mutableStateOf(emptyMap())
        private set
    var outgoing: List<Outgoing> by mutableStateOf(emptyList())
        private set
    var photos: List<SendingPhoto> by mutableStateOf(emptyList())
        private set
    /** Chats with messages before those on screen. */
    var hasEarlier: Set<String> by mutableStateOf(emptySet())
        private set
    /** Why messages of a chat still wait, although there is a connection. */
    var waitingFor: Map<String, String> by mutableStateOf(emptyMap())
        private set
    class Typing(val user: String, val until: Long)
    /** Who is typing, by room, with the time it stops being shown. */
    var typing: Map<String, Typing> by mutableStateOf(emptyMap())
        private set
    var online by mutableStateOf(true)
        private set
    /** Since when there has been no connection, if there is none now. */
    var brokenAt by mutableLongStateOf(now())
        private set
    var error: String? by mutableStateOf(null)
    /** The invite link that opened the app, kept through sign-up until it is shown. */
    var openedInvite: Invite.Code? by mutableStateOf(null)

    var keys: MyKeys? by mutableStateOf(null)
        private set
    /** My own list, once its signatures were checked. The names and dates in [keys] are only the server's word. */
    var mine: Listed? by mutableStateOf(null)
        private set
    /** A new recovery code, until its owner has kept it. */
    var codeToKeep: String? by mutableStateOf(null)
        private set
    private var allowed by mutableStateOf(false)
    /** Consent belongs to the person, not to the device. */
    var aiAllowed: Boolean
        get() = allowed
        set(new) {
            allowed = new
            account?.let { Place.set("aiAllowed:$it", new) }
            // They have a button each, for whoever still wants them answered.
            if (!new) queued.clear()
        }

    /** Stickers that I have made, the newest first. Only this device has them. */
    var stickers: List<OwnSticker> by mutableStateOf(emptyList())
        private set
    /** Goes on when its page is closed. */
    val maker = StickerMaker(this)
    var stickerAiAllowed: Boolean by mutableStateOf(false)
        private set

    sealed interface Doubt {
        /** Their key is not the one this device knows. The new list, to accept once they confirm it. */
        data class NewKey(val list: String) : Doubt
        /** They had this name before. The key is the same. */
        data class Renamed(val before: String) : Doubt
        /** The server's answer contradicts itself. */
        data object Mismatch : Doubt
        /** Their account has ended. If they began anew, the other one is somebody else at first. */
        data class Closed(val begunAnew: Boolean) : Doubt
    }
    /** Why nothing can be sent in a chat right now. */
    sealed interface Stop {
        data class Person(val user: User, val doubt: Doubt) : Stop
        /** Someone brought me in, and these people are there. I say whether that is right. */
        data class Invited(val who: List<User>) : Stop
        /** I am in there on another device. These people are there, whom this one does not know yet. */
        data class Another(val who: List<User>) : Stop
        /** Another device of mine, or whoever made the group, has yet to let this one in. */
        data object Starting : Stop
        data object Out : Stop
        /** Not who belongs in a chat of its kind, whatever this device knew before. */
        data object Broken : Stop
    }
    var doubts: Map<String, Doubt> by mutableStateOf(emptyMap())
        private set
    private var strangers: Set<String> by mutableStateOf(emptySet())
    private var people = People(session?.user?.id ?: "")
    /** The lists already compared, by person. */
    private val checked = HashMap<String, String>()
    private class Newcomer(val ticket: Ticket, val mine: Listed, val recovery: Recovery)
    /** Made once per ticket. A second key would leave the first one's code behind. */
    private var newcomer: Newcomer? = null

    /** People I added or accepted myself, who may be new to this device. */
    private val vouched = HashSet<String>()
    /** Goes up with every key remembered. An answer asked for before that may be out of date. */
    private var pinWrites = 0
    /** To look at it again with what my other devices know. */
    private var lastHome: Home? = null
    /** Answers for the home screen are only used in the order they were asked for. */
    private var homesAsked = 0
    private var homesUsed = 0
    /** The recovery code is being replaced, so the one that opens the package may be the old one. */
    private var swapping = false

    /** What became of my history the last time this device looked. */
    var history: Talk.History? by mutableStateOf(null)
        private set
    var ledger: Talk.Ledger? by mutableStateOf(null)
        private set
    /** Everything there is comes in for the first time. */
    var catchingUp by mutableStateOf(false)
        private set
    /** My other devices, after I came back with the code: any of them may be lost. */
    var oldDevices: List<MyKeys.Device> by mutableStateOf(emptyList())
        private set

    /** The wish to start over that I have already been asked about. */
    var seenRestart: MyKeys.Restart? by mutableStateOf(null)
    /** Another device that wants to begin again without my key. */
    val intruder: MyKeys.Restart? get() = keys?.restart?.takeIf { it.device != thisDevice && it != seenRestart }

    private var vault: Vault? = null
    private var talk: Talk? = null
    /** What this device knows about each chat, and what the server says there is. */
    private var chats: Map<String, Talk.Chat> by mutableStateOf(emptyMap())
    /** What was agreed on, from the last time, until [synced]. */
    private var keptPlans: Map<String, List<Card>> by mutableStateOf(emptyMap())
    private var keptTasks: Map<String, List<UserTask>> by mutableStateOf(emptyMap())
    private var listed: List<Room> by mutableStateOf(emptyList())
    /** When the server was asked for them. */
    private var listedAt = 0L
    /** [chats] is from now, not from the last time. */
    private var synced by mutableStateOf(false)
    /** The answers of the server were checked since the app started, so messages may go out. */
    private var ready = false
    private val shown = HashMap<String, Int>()
    private var savedDrafts: Map<String, String> = emptyMap()
    private var saving: Job? = null
    private var syncing = false
    private var storageFailed = false
    private var syncAgain = false
    private var flushing = false
    private var sendingPhotos = false
    private var retrying: Job? = null
    /** Looks again after the server failed for some chat. */
    private var looking: Job? = null
    private var lookingWait = 5L
    /** Everyone seen so far. What somebody said keeps their name after they have left. */
    private var seen: Map<String, User> by mutableStateOf(emptyMap())

    /** The chat on screen. New messages there count as read. */
    var openRoom: String? = null
        private set

    private var socket: Api.Live? = null
    private var lastTyping = 0L

    fun room(id: String): Room? = rooms.firstOrNull { it.id == id }

    init {
        loadConsent()
        // What was here last time is on screen before the network answers. If that fails, it is
        // tried again when connecting.
        if (session?.active == true) maybe { openVault() }
    }

    // Signing in

    /** What signing in does to the account that was used here. Its unsent messages would go. */
    enum class Switch { None, Other, BegunAnew }
    fun replaces(account: String, handle: String?): Switch {
        val last = Secrets.certainLast()
        if (last == null || last.id == account) return Switch.None
        // The same ID with another number: either I began anew elsewhere, or somebody pretends that.
        return if (last.handle == handle) Switch.BegunAnew else Switch.Other
    }

    /** A phone number was proved, and it has an account. */
    suspend fun signIn(ticket: Ticket) {
        val known = device(ticket.account)
        try { start(signIn(ticket, known)) } catch (error: ApiError) {
            if (error.status != 409) throw error
            // It can only come back as a new device. But the old key goes only once the signed
            // list shows that it was removed: the server's word alone must not be enough.
            val pin = People(ticket.account)[ticket.account]?.pin
            val list = error.list ?: throw error
            var changed = false
            val now = try { Keys.check(ticket.account, list, pin) } catch (problem: KeyError) {
                if (problem.word != "changed") throw problem
                // Perhaps I began again elsewhere. The new device waits, and the owner is asked.
                changed = true
                Keys.check(ticket.account, list, null)
            }
            if (known.public !in now.removed) throw error
            val new = Keys.newDevice()
            val session = signIn(ticket, new)
            // Without a record of my own, any list looks good.
            val before = Secrets.before(ticket.account)
            if ((changed || pin == null) && before.none { it.public == known.public }) Secrets.saveBefore(before + known, ticket.account)
            Secrets.save(new, ticket.account)
            start(session)
        }
        keepEmail(ticket, ticket.account)
        if (waiting) checkWaiting() else maybe { loadKeys() }
    }

    /** Which account a recovery code belongs to. */
    suspend fun find(code: String): Findings = try {
        val found: Findings = Api.call("POST", "/v1/find", null, mapOf("finder" to Keys.finder(code)))
        // Only the code can tell whether this is really its account.
        Keys.tryCode(found.account, found.list, People(found.account)[found.account]?.pin, code, found.sealed)
        found
    } catch (e: ApiError) { throw if (e.status == 404) KeyError("wrong_code") else e }

    /** Goes back to an account with its code, from a number that it does not know yet. */
    suspend fun comeBack(found: Findings, ticket: Ticket, code: String) {
        val account = found.account
        var device = device(account)
        val pin = People(account)[account]?.pin
        val now = Keys.check(account, found.list, pin)
        if (device.public in now.active + now.removed) {
            val before = Secrets.before(account)
            if (before.none { it.public == device.public }) Secrets.saveBefore(before + device, account)
            device = Keys.newDevice()
            Secrets.save(device, account)
        }
        val approval = Keys.swapLogin(account, found.list, pin, code, found.sealed, ticket.ticket)
        val session: Session = Api.call("POST", "/v1/return", null, proof(device, ticket) + mapOf("finder" to Keys.finder(code), "approval" to approval))
        if (session.user.id != account) throw KeyError("bad_list")
        start(session)
        keepEmail(ticket, account)
        recover(code)
    }

    private suspend fun signIn(ticket: Ticket, device: Keys.Device): Session = same(ticket, Api.call("POST", "/v1/signin", null, proof(device, ticket)))

    /** What is remembered here is kept by account, so the server must not mix accounts up. */
    private fun same(ticket: Ticket, session: Session): Session = if (session.user.id == ticket.account) session else throw KeyError("bad_list")

    suspend fun signUp(ticket: Ticket, handle: String, name: String) {
        val account = ticket.account
        if (newcomer?.ticket != ticket) {
            // A new account has an id never seen here. Otherwise the server wants me to replace my own key.
            val before = People(account)
            if (before.damaged || before[account] != null || Secrets.codes(account).isNotEmpty()) throw KeyError("bad_list")
        }
        val device = device(account)
        if (newcomer?.ticket != ticket) newcomer = Keys.newPerson(account, device).let { (mine, recovery) -> Newcomer(ticket, mine, recovery) }
        val newcomer = newcomer ?: return
        // Kept before asking: if the answer gets lost, the account may exist all the same.
        Secrets.saveCodes(listOf(newcomer.recovery.code), account)
        People(account).remember(account, newcomer.mine.pin)
        unkept(true, account)
        val body = proof(device, ticket) + mapOf("handle" to handle, "name" to name, "list" to newcomer.mine.list, "sealed" to newcomer.recovery.sealed, "box" to newcomer.recovery.box)
        start(same(ticket, Api.call("POST", "/v1/signup", null, body)))
        keepEmail(ticket, account)
        this.newcomer = null
        codeToKeep = newcomer.recovery.code
    }

    /** Whether nobody has this ID yet, or nothing if the server does not say. Signing up finds out in any case. */
    suspend fun isFree(handle: String, ticket: Ticket): Boolean? = try {
        Api.call<Map<String, Boolean>, _>("POST", "/v1/signup/check", null, mapOf("ticket" to ticket.ticket, "handle" to handle))["free"]
    } catch (e: CancellationException) { throw e } catch (_: Exception) { null }

    /** To show later which of their Google accounts it is. */
    private fun keepEmail(ticket: Ticket, account: String) { if (ticket.email != null) Secrets.saveEmail(ticket.email, account) }

    /** The same for somebody who signed in before this device kept it. */
    fun learnEmail(ticket: Ticket) {
        val account = account ?: return
        if (ticket.user?.id != account) throw ApiError(0, "${ticket.email ?: "この Google アカウント"} は、このアカウントのログインには登録されていません。")
        keepEmail(ticket, account)
    }

    private fun device(account: String): Keys.Device = Secrets.certainDevice(account) ?: Keys.newDevice().also { Secrets.save(it, account) }

    private fun proof(device: Keys.Device, ticket: Ticket): Map<String, String> =
        // Not the name its owner gave it, which often contains their own.
        mapOf("ticket" to ticket.ticket, "device" to device.public, "device_name" to Build.MODEL.take(40), "signature" to Keys.signature(device, ticket.ticket))

    private fun start(new: Session) {
        // Someone else's chats and unsent messages must not show up here.
        if (me?.id != new.user.id) { forget(); Photos.forget() }
        Vault.eraseOthers(new.user.id, Place.settings.getString("before:${new.user.id}", null))
        leaving(false, new.user.id)
        people = People(new.user.id)
        set(new)
        me = new.user
        wasEnded = false
        Secrets.last = null
        loadConsent()
    }

    private fun loadConsent() { account?.let { allowed = Place.isSet("aiAllowed:$it"); stickerAiAllowed = Place.isSet("stickerAi:$it") } }

    /** Takes this device off my list, then forgets everything on it. If my list is in doubt, it
     * can only end the sign-in. */
    suspend fun signOut() {
        Calls.hang()
        val account = account ?: return
        if (Secrets.start(account) != null) {
            // My new beginning may have taken effect unnoticed. Then its code must be shown first.
            val waited = waiting
            loadKeys()
            if (waited && !waiting) return
        }
        try {
            if (waiting) throw KeyError("not_listed")
            change(remove = listOf(myDevice().public))
        } catch (_: KeyError) {
            if (waiting && mine == null) {
                maybe { loadKeys() }
                // Let in meanwhile, or already signed out.
                if (this.account != account || !waiting) return
            }
            val out: Empty? = maybe { Api.call("POST", "/v1/logout", token) }
            if (this.account != account) return
            // Only a checked list without this device may cost me my key, not the server's word.
            // While waiting, nothing here may go: it is all that is left of an ended sign-in.
            if (waiting || myDoubt != null || mine?.active?.contains(thisDevice ?: "") != false || Secrets.before(account).isNotEmpty()) {
                // Otherwise the new beginning still waits on the server, and needs its code.
                if (out != null) maybe { Secrets.save(null as NewStart?, account) }
                end()
                wasEnded = false
                return
            }
        }
        if (this.account == account) leave(account)
    }

    /** Set while this device takes itself off, in case the answer gets lost. */
    private fun leaving(value: Boolean, account: String) = Place.set("leaving:$account", value)

    /** The person is done with this device. */
    private fun leave(account: String) {
        // If the app is killed on the way, the next refusal by the server finishes this.
        leaving(true, account)
        close()
        Vault.erase(account)
        Photos.forget()
        maybe { Secrets.save(null as Keys.Device?, account) }
        maybe { Secrets.saveBefore(emptyList(), account) }
        maybe { Secrets.save(null as NewStart?, account) }
        Secrets.forgetCodes(account)
        Secrets.saveEmail(null, account)
        Secrets.last = null
        disconnect()
        leaving(false, account)
        Place.forget("aiAllowed:$account")
        Place.forget("stickerAi:$account")
        allowed = false; stickerAiAllowed = false
        wasEnded = false
        forget()
    }

    /** The server no longer accepts this sign-in. What is on the device stays for the next one:
     * the server alone must not be able to erase it. */
    private fun end() {
        val user = session?.user ?: return
        if (Place.isSet("leaving:${user.id}")) return leave(user.id)
        Secrets.last = user
        disconnect()
        wasEnded = true
    }

    private fun disconnect() {
        saveNow()
        close()
        set(null)
        socket?.cancel()
        keys = null; mine = null; openRoom = null; codeToKeep = null; seenRestart = null
        history = null; ledger = null; oldDevices = emptyList(); catchingUp = false
    }

    private fun close() {
        Calls.reset()
        saving?.cancel()
        retrying?.cancel()
        looking?.cancel()
        talk?.stop()
        vault?.close()
        vault = null; talk = null; ready = false; synced = false; saving = null
        thinking = null; queued.clear()
        // Nobody would hear of it if one were cancelled.
        Reminders.set(emptyList(), emptyList())
        Push.forget()
    }

    private fun forget() {
        me = null; loaded = false; people = People(); lastHome = null
        doubts = emptyMap(); strangers = emptySet(); checked.clear(); codeToKeep = null; vouched.clear()
        friends = emptyList(); requests = emptyList(); joined = emptyList(); rooms = emptyList()
        chats = emptyMap(); keptPlans = emptyMap(); keptTasks = emptyMap(); listed = emptyList(); waitingFor = emptyMap(); seen = emptyMap()
        told.clear(); written.clear(); namedDesk = null
        stickers = emptyList(); maker.forget()
        messages = emptyMap(); replying = emptyMap(); jump = null; outgoing = emptyList(); photos = emptyList(); typing = emptyMap(); drafts = emptyMap()
        savedDrafts = emptyMap(); shown.clear(); hasEarlier = emptySet()
    }

    // My devices

    private val account: String? get() = session?.user?.id
    val thisDevice: String? get() = account?.let { Secrets.device(it) }?.public

    private fun myDevice(): Keys.Device = account?.let { Secrets.device(it) } ?: throw KeyError("not_listed")

    private fun remember(id: String, pin: Pin, met: Boolean? = null, compared: Boolean = false, user: User? = null, name: String? = null, settles: Boolean = false) {
        if (people[id]?.pin != pin) pinWrites += 1
        people.remember(id, pin, met, compared, user, name, settles || id == account)
    }

    suspend fun loadKeys(): MyKeys {
        val account = account ?: stopped()
        val token = token ?: stopped()
        try {
            var tries = 0
            while (true) {
                val before = pinWrites
                val new: MyKeys = Api.call("GET", "/v1/keys", token)
                if (account != this.account) stopped()
                tries += 1
                // Something newer was learned while this was on its way.
                if (before != pinWrites && tries < 3) continue
                if (new.user.id != account) beginAnew(new, account)
                take(new, new.user.id)
                giveBox(new)
                return new
            }
        } catch (e: ApiError) {
            if (e.status == 401 && token == this.token) end()
            throw e
        }
    }

    /** The new account that this device asked for has taken the place of the lost one. Only that one:
     * the server cannot lead me anywhere else. */
    private fun beginAnew(new: MyKeys, old: String) {
        val begun = Secrets.start(old)
        val device = Secrets.device(old)
        val token = token
        if (begun == null || device == null || token == null || begun.account != new.user.id || begun.device != device.public) throw KeyError("bad_list")
        val now = Keys.check(begun.account, new.list, begun.pin)
        // Everything is kept under the new number first. If this is interrupted, it is done again.
        Secrets.save(device, begun.account)
        Secrets.saveCodes(listOf(begun.recovery.code), begun.account)
        People(begun.account).remember(begun.account, now.pin)
        unkept(true, begun.account)
        Place.set("before:${begun.account}", old)
        start(Session(token, new.user, new.active))
        maybe { Secrets.save(null as NewStart?, old) }
        maybe { Secrets.save(null as Keys.Device?, old) }
    }

    /** Lets my other devices leave the key of my history for a code from before there was one. */
    private suspend fun giveBox(now: MyKeys) {
        val account = account ?: return
        if (waiting || now.codeN != 0L || swapping) return
        val code = currentCode(now) ?: return
        val box = maybe { Keys.firstBox(account, now, people[account]?.pin, myDevice(), code) } ?: return
        maybe { Api.call<Empty, _>("PUT", "/v1/history/box", token, mapOf("box" to box)) }
    }

    /** Everything about my own list is decided here, however the news arrived. */
    private fun take(new: MyKeys, account: String) {
        keys = new
        val me = thisDevice ?: ""
        try {
            val now = Keys.check(account, new.list, people[account]?.pin)
            if (people[account] == null && (people.damaged || account in people.unsure)) throw KeyError("changed")
            remember(account, now.pin)
            mine = now
            doubts = doubts - account
        } catch (e: Exception) {
            mine = null
            // The key of an account never changes. I am only asked if this device has lost its record.
            val lost = people[account] == null || account in people.unsure
            doubts = doubts + (account to if (lost && (e as? KeyError)?.word == "changed") Doubt.NewKey(new.list) else Doubt.Mismatch)
        }
        val mine = mine
        val active = new.active && mine?.active?.contains(me) == true
        if (mine != null && !active) {
            val before = Secrets.before(account).firstOrNull { it.public in mine.active }
            if (before != null && maybe { Secrets.save(before, account) } != null) {
                // The list that made me take a new key was made up: the old one is still good.
                maybe { Secrets.saveBefore(emptyList(), account) }
                return end()
            }
        }
        session?.let { if (active != it.active) set(it.copy(active = active)) }
        if (!active) return
        leaving(false, account)
        // Let in after all, so there is no need for a new account.
        if (Secrets.start(account) != null) maybe { Secrets.save(null as NewStart?, account) }
        if (Place.isSet("old:$account")) {
            oldDevices = new.devices.filter { it.key != me && it.key in mine.active }
            // Those that are added later are not old ones.
            if (oldDevices.isEmpty()) oldDevicesAreHere()
        }
        if (!swapping && Place.isSet("unkept:$account")) currentCode(new)?.let { if (it != codeToKeep) codeToKeep = it }
    }

    /** My own key is another one now, if I began again on another device. */
    /** Their key is not in the public record, and I have not compared it myself. */
    fun isUnlisted(id: String): Boolean = ledger?.faults.orEmpty().any { it.kind == Talk.Ledger.Kind.Person && it.account == id } && id !in comparisons

    /** Whose key I have compared, here or on another device of mine, and which comparison it was. */
    private val comparisons: Map<String, Long> get() {
        val all = people.known.mapValues { it.value.count }.toMutableMap()
        for ((id, told) in people.told.orEmpty()) if (people[id]?.pin?.person == told.person) all[id] = maxOf(all[id] ?: 0L, told.count)
        return all.filter { it.value > 0 }
    }

    /** What of it concerns me still. A key that I have compared myself is beyond doubt. */
    val ledgerFaults: List<Talk.Ledger.Fault> get() = ledger?.faults.orEmpty().filter { it.kind != Talk.Ledger.Kind.Person || isUnlisted(it.account) }

    /** False keys of people about whom no chat asks, mostly because they are gone. */
    val ledgerFaultsOfTheGone: List<Talk.Ledger.Fault> get() {
        if (!synced) return emptyList()
        // By what is on screen. The server could name them in a room that nobody sees. Only this question speaks of the record.
        val asked = rooms.mapNotNull { stop(it) as? Stop.Person }.filter { it.doubt is Doubt.NewKey }.map { it.user.id }.toSet()
        return ledgerFaults.filter { it.kind == Talk.Ledger.Kind.Person && it.account !in asked }
    }

    /** As this device knows them. The server may call them something else once they are gone. */
    fun knownName(id: String): String = people[id]?.name ?: user(id).name

    private val names: Map<String, String> get() = (listOfNotNull(me) + friends + listed.flatMap { it.members }).filter { it.handle.isNotEmpty() }
        // By what I know them. Another one from the server is a doubt, and must not be what is looked up.
        .associate { it.id to (people.handleOf(it.id) ?: it.handle) }

    /** Nobody could tell for days whether the keys are right. */
    val isLedgerLate: Boolean get() {
        val ledger = ledger ?: return false
        val day = 86_400_000L
        return ledger.since?.let { now() - it > 3 * day } == true || ledger.at > 0 && ledger.at - ledger.made > day
    }

    suspend fun readLedger(faults: List<Talk.Ledger.Fault>) {
        attempt {
            val talk = talk
            if (talk == null || !synced) throw ApiError(0, "接続中です。少し待ってから、もう一度お試しください。")
            talk.ledgerRead(faults.map { it.id })
            reload()
        }
    }

    val myDoubt: Doubt? get() = account?.let { doubts[it] }

    suspend fun acceptMyNewKey(list: String) {
        val account = account
        if (account == null || doubts[account] != Doubt.NewKey(list)) throw changedMeanwhile
        val now = Keys.check(account, list, null)
        remember(account, now.pin)
        // If my old key is on it after all, that one comes back.
        if (Secrets.before(account).none { it.public in now.active }) maybe { Secrets.saveBefore(emptyList(), account) }
        loadKeys()
    }

    /** While waiting: goes in once another device allows it. */
    suspend fun checkWaiting() { if (waiting) maybe { loadKeys() } }

    /** The current recovery code is kept on this phone. */
    val hasCode: Boolean get() = keys?.let { currentCode(it) } != null

    suspend fun recoverWithSavedCode() = recover(currentCode(loadKeys()) ?: throw KeyError("wrong_code"))

    @Serializable private class NewList(val list: String, val parcel: String? = null, val swap: Recovery.Swap? = null)

    suspend fun recover(code: String) {
        val account = account ?: return
        val now = loadKeys()
        val (mine, parcel) = Keys.recover(account, now, people[account]?.pin, myDevice(), code)
        // Whoever comes back this way may have lost the phone before. That is asked next.
        Place.set("old:$account", true)
        Api.call<Empty, _>("PUT", "/v1/keys/list", token, NewList(mine.list, parcel))
        maybe { remember(account, mine.pin) }
        maybe { Secrets.saveCodes(listOf(Keys.tryCode(account, mine.list, mine.pin, code, now.sealed)), account) }
        loadKeys()
    }

    /** Taking a device off may close the only way to the conversations from before. */
    val beforeRemoving: String get() =
        if (history == Talk.History.Waiting && !hasCode) "前の会話が、まだこの端末に届いていません。先に「スマホを替える・なくした」の「復元コードで受け取る」を使わないと、受け取れなくなることがあります。\n" else ""

    /** Every device that is still on the list is at hand. */
    fun oldDevicesAreHere() {
        account?.let { Place.forget("old:$it") }
        oldDevices = emptyList()
    }

    suspend fun allow(key: String) = change(add = listOf(key))

    /** Takes lost devices off and makes the recovery code they may know useless. Returns false if
     * the code could not be replaced because it is not on this device. */
    suspend fun removeDevices(lost: List<String>): Boolean {
        val account = account ?: return false
        if (swapping) throw ApiError(1, "前の変更がまだ終わっていません。少し待ってから、もう一度お試しください。")
        if (history == Talk.History.Waiting && lost.isNotEmpty()) currentCode(loadKeys())?.let { code ->
            // What the lost device left for the code counts only as long as that is on the list.
            try { bringHistory(code) } catch (e: KeyError) { if (e.word != "nothing_left") throw e }
        }
        swapping = true
        try {
            val now = loadKeys()
            val old = currentCode(now)
            if (old == null) {
                change(remove = lost)
                return false
            }
            val new = Keys.newCode(account, now, people[account]?.pin, myDevice(), old, people.boxNumber)
            // An earlier try may still reach the server, so its code stays until this one is confirmed.
            Secrets.saveCodes(listOf(new.code) + Secrets.codes(account), account)
            unkept(true, account)
            change(remove = lost, swap = new.swap)
            maybe { people.rememberBox(new.box) }
            codeToKeep = new.code
            Secrets.saveCodes(listOf(new.code), account)
            return true
        } finally { swapping = false }
    }

    private suspend fun change(add: List<String> = emptyList(), remove: List<String> = emptyList(), swap: Recovery.Swap? = null) {
        val account = account ?: return
        val now = loadKeys()
        val device = myDevice()
        val mine = Keys.change(account, now.list, people[account]?.pin, device, add, remove)
        val last = device.public in remove
        if (last) leaving(true, account)
        if (mine.list != now.list) {
            Api.call<Empty, _>("PUT", "/v1/keys/list", token, NewList(mine.list, swap = swap))
        } else if (swap != null) {
            // Another device was quicker with the list, but the code still has to change.
            Api.call<Empty, _>("PUT", "/v1/keys/sealed", token, swap)
        }
        maybe { remember(account, mine.pin) }
        // It is done, even if looking at the result fails.
        if (!last) maybe { loadKeys() }
    }

    /** The recovery code, if this device has it. */
    fun currentCode(now: MyKeys): String? {
        val account = account ?: return null
        return Secrets.codes(account).firstNotNullOfOrNull { code -> maybe { Keys.tryCode(account, now.list, people[account]?.pin, code, now.sealed) } }
    }

    /** Takes a code from paper. Throws if it is not the current one. */
    suspend fun keepCode(code: String) {
        val account = account ?: return
        val now = loadKeys()
        Secrets.saveCodes(listOf(Keys.tryCode(account, now.list, people[account]?.pin, code, now.sealed)), account)
    }

    suspend fun renewCode() { if (!removeDevices(emptyList())) throw KeyError("wrong_code") }

    /** Survives a restart of the app, until the owner says that the code is written down. */
    private fun unkept(value: Boolean, account: String) = Place.set("unkept:$account", value)

    fun codeIsKept() {
        codeToKeep = null
        account?.let { unkept(false, it) }
    }

    /** Everything is lost: asks to begin again with a new key. */
    suspend fun startOver() {
        val account = account ?: return
        val device = myDevice()
        val begun = Secrets.start(account)?.takeIf { it.device == device.public } ?: run {
            val new = UUID.randomUUID().toString()
            val (mine, recovery) = Keys.newPerson(new, device)
            NewStart(new, device.public, mine.list, mine.pin, recovery).also { Secrets.save(it, account) }
        }
        Api.call<MyKeys.Restart, _>("POST", "/v1/restart", token, mapOf("list" to begun.list, "sealed" to begun.recovery.sealed, "box" to begun.recovery.box))
        loadKeys()
    }

    suspend fun finishStartingOver() {
        Api.call<Empty>("POST", "/v1/restart/finish", token)
        loadKeys()
    }

    suspend fun stopStartingOver() {
        val account = account ?: return
        Api.call<Empty>("DELETE", "/v1/restart", token)
        // If it had already taken effect, this puts it to use before it is thrown away.
        loadKeys()
        maybe { Secrets.save(null as NewStart?, account) }
    }

    /** The account goes in a week. Until then any of my devices can take it back. */
    suspend fun askToDelete() {
        Api.call<Map<String, Long>>("DELETE", "/v1/me", token)
        loadKeys()
    }

    /** Back from the page on which a member of Tachyon leaves. Whether they did only Tachyon knows. */
    suspend fun recheckMember() {
        // Any page can send the link that leads here.
        val account = account?.takeIf { !waiting } ?: return
        // They are not here yet if the app was ended while the browser was open.
        if ((keys ?: maybe { loadKeys() })?.tachyon != true) return
        try {
            val said: Map<String, Boolean> = Api.call("POST", "/v1/member/recheck", token)
            if (said["left"] == true && this.account == account) end()
        } catch (e: ApiError) {
            // 401: the server was quicker, and has already ended this sign-in.
            if (e.status != 401) error = e.message
        }
    }

    suspend fun stay() {
        Api.call<Empty>("POST", "/v1/me/stay", token)
        loadKeys()
    }

    /** Before this device forgets everything: whether my history has it all. */
    suspend fun everythingIsKept(): Talk.Kept {
        val (talk, mine) = talk to mine
        if (!ready || !online || talk == null || mine == null) return Talk.Kept(kept = false, handed = true)
        return maybe { talk.keep(mine.list, people.box) } ?: Talk.Kept(kept = false, handed = true)
    }

    @Serializable private class Parcels(val parcels: List<String>)
    /** This device was let in, but nobody handed it my history, and perhaps nobody is left who could. */
    suspend fun bringHistory(code: String) {
        val account = account ?: return
        val now = loadKeys()
        val good = Keys.tryCode(account, now.list, people[account]?.pin, code, now.sealed)
        val parcel = Keys.passOn(account, now, people[account]?.pin, myDevice(), good)
        val log = maybe {
            val about = plain.parseToJsonElement(parcel).jsonObject.getValue("about").jsonPrimitive.content
            plain.parseToJsonElement(about).jsonObject.getValue("log").jsonPrimitive.content
        } ?: throw KeyError("")
        Api.call<Empty, _>("PUT", "/v1/history/$log/parcels", token, Parcels(listOf(parcel)))
        maybe { Secrets.saveCodes(listOf(good), account) }
        sync()
    }

    suspend fun beginHistoryAnew() {
        val (talk, mine) = talk to mine
        if (!ready || !online || talk == null || mine == null) throw connecting
        talk.keepAnew(mine.list)
        sync()
    }

    /** Adds a number, or moves to a new one. Takes the recovery code on this device. */
    suspend fun addLogin(ticket: Ticket) {
        val account = account ?: return
        val now = loadKeys()
        val code = currentCode(now) ?: throw KeyError("needs_code")
        val signature = Keys.swapLogin(account, now.list, people[account]?.pin, code, now.sealed, ticket.ticket)
        Api.call<Empty, _>("POST", "/v1/logins", token, mapOf("ticket" to ticket.ticket, "signature" to signature))
        maybe { loadKeys() }
    }

    // Whom to trust

    private val changedMeanwhile get() = ApiError(1, "確かめている間に、情報がまた変わりました。もう一度確かめてください。")
    private val connecting get() = ApiError(0, "接続中です。少し待ってから、もう一度お試しください。")

    private fun doubt(id: String, doubt: Doubt?) { doubts = if (doubt == null) doubts - id else doubts + (id to doubt) }

    /** Compares every list and whom each chat is with from the server with what this device remembers. */
    private fun check(home: Home) {
        val me = home.me
        if (me.handle != session?.user?.handle) throw KeyError("bad_list")
        // Said twice in different ways, only one of the two would be compared.
        val said = HashMap<String, User>()
        for (user in listOf(me) + home.friends + home.requests + home.joined + home.rooms.flatMap { it.members }) {
            said.put(user.id, user)?.let { if (it != user) throw KeyError("bad_list") }
        }
        if (home.rooms.map { it.id }.toSet().size != home.rooms.size) throw KeyError("bad_list")
        val users = (home.friends + home.rooms.flatMap { it.members }).associateBy { it.id } - me.id
        if (people.damaged) people.startAgain(users.keys + me.id)
        for ((id, user) in users) {
            if (home.closed?.containsKey(id) == true) {
                // Without an ID or a name of their own there is nothing left to compare but the key.
                doubt(id, Doubt.Closed(begunAnew = home.closed[id] != null))
                checked.remove(id)
                // The server may say this of anybody and take it back, so nothing new is learned here.
                val known = people[id]
                val list = home.lists[id]
                if (known != null && id !in people.unsure && list != null) {
                    val now = maybe { Keys.check(id, list, known.pin) }
                    if (now != null) remember(id, now.pin) else doubt(id, Doubt.Mismatch)
                }
                continue
            }
            val list = home.lists[id]
            if (user.handle == me.handle || people.contradicts(id, user.handle)) {
                // Somebody new with an ID that I know may have begun anew, and I accepted them on
                // another device. Only I can tell.
                val anew = user.handle != me.handle && isAnew(user)
                doubt(id, if (anew && list != null) Doubt.NewKey(list) else Doubt.Mismatch)
                checked.remove(id)
                continue
            }
            if (list == null) {
                doubt(id, Doubt.Mismatch)
                checked.remove(id)
                continue
            }
            val mark = "${user.handle}\n${user.name}\n$list"
            if (checked[id] == mark) continue
            try {
                val now = Keys.check(id, list, people[id]?.pin)
                // A bot has one device for good. And its key is known from its screen, never from
                // the server: read here, or on another device of mine.
                if (user.isBot && (now.active.size != 1 || now.removed.isNotEmpty())) throw KeyError("bad_list")
                val told = people.told?.get(id)?.person
                val isTold = user.isBot && told == now.pin.person
                // My other devices know better than the server who somebody is that is new here.
                if (people[id] == null && (user.isBot || told != null) && told != now.pin.person) throw KeyError("changed")
                val unknown = people.lost && people[id] == null && id !in vouched
                // I have compared exactly this key on another device, and only here they are new.
                val compared = people.told?.get(id)?.let { it.count > 0 && it.person == now.pin.person } == true
                if (!isTold && (unknown || id in people.unsure || isUnlisted(id) && !compared)) throw KeyError("changed")
                val before = people[id]?.name
                if (before != null && before != user.name) {
                    remember(id, now.pin, settles = isTold)
                    doubt(id, Doubt.Renamed(before))
                } else {
                    remember(id, now.pin, user = user, settles = isTold)
                    doubt(id, null)
                }
            } catch (e: Exception) {
                doubt(id, if ((e as? KeyError)?.word == "changed") Doubt.NewKey(list) else Doubt.Mismatch)
            }
            checked[id] = mark
        }
        namedDesk = null
        for (room in home.rooms) {
            val now = room.members.map { it.id }.sorted()
            val others = room.members.filter { it.id != me.id }
            val fits = when (room.kind) {
                // The server names the chats between two people, and devices name groups. So neither
                // can be passed off as the other.
                "direct" -> "-" in room.id && others.size == 1 && (people.rooms[room.id] ?: now) == now
                "secretary" -> "-" !in room.id && others.isEmpty() && (people.desk ?: room.id) == room.id
                // Who is in a group is not for the server to say.
                else -> "-" !in room.id && room.id != people.desk
            }
            strangers = if (fits && others.size == room.members.size - 1) strangers - room.id else strangers + room.id
            if (fits && room.kind == "direct") people.rememberRoom(room.id, now)
            if (fits && room.kind == "secretary") namedDesk = room.id
        }
    }

    /** Nothing is sent to this chat until this is settled. */
    fun stop(room: Room): Stop? {
        if (room.id in strangers) return Stop.Broken
        val chat = chats[room.id]
        if (chat != null && synced) {
            if (room.isSecretary) {
                if ((chat.people + chat.ask).any { it != me?.id }) return Stop.Broken
                // Only a device of mine that is gone was in there.
                if (chat.ask.isNotEmpty()) return if (chat.own) Stop.Another(chat.ask.map { user(it) }) else Stop.Broken
                if (!chat.inside) return Stop.Starting
            } else if (room.kind == "direct") {
                if (!room.members.map { it.id }.containsAll(chat.people + chat.ask)) return Stop.Broken
            } else if (chat.ask.isNotEmpty()) {
                val who = chat.ask.map { user(it) }
                return if (chat.own) Stop.Another(who) else Stop.Invited(who)
            }
            if (room.kind == "group" && !chat.inside) return if (listed.any { it.id == room.id }) Stop.Starting else Stop.Out
        }
        return room.members.firstNotNullOfOrNull { user ->
            val doubt = doubts[user.id].takeIf { user.id != me?.id }
            // A device in the group takes them out in a moment.
            if (doubt == null || doubt is Doubt.Closed && room.kind == "group") null else Stop.Person(user, doubt)
        }
    }

    private fun trust(roomId: String) {
        // What is on screen may be from last time.
        if (!ready) throw connecting
        val room = room(roomId) ?: throw ApiError(1, "このトークは見つかりません。")
        throw ApiError(1, when (val stop = stop(room)) {
            null -> return
            is Stop.Person -> when {
                stop.doubt is Doubt.Closed -> if (stop.user.isBot) "このボットは削除されました。" else "${stop.user.name}さんは、このアカウントを使わなくなりました。"
                stop.user.isBot -> "${stop.user.name}を確かめるまで、このトークには送れません。"
                else -> "${stop.user.name}さんを確かめるまで、このトークには送れません。"
            }
            is Stop.Invited, is Stop.Another -> "参加している人を確かめるまで、このトークには送れません。"
            Stop.Starting -> "このトークの準備をしています。少し待ってから、もう一度お試しください。"
            Stop.Out -> "このトークには、もう参加していません。"
            Stop.Broken -> "このトークの情報が食い違っているため、送れません。"
        })
    }

    /** The owner checked what [stop] says by another way. Refused if it says something else by now. */
    suspend fun accept(stop: Stop, room: Room) {
        attempt {
            if (room(room.id)?.let { stop(it) } != stop) throw changedMeanwhile
            if (stop is Stop.Person) {
                val user = stop.user
                val doubt = stop.doubt
                if (doubt is Doubt.NewKey) {
                    val pin = Keys.check(user.id, doubt.list, null).pin
                    if (isAnew(user)) people.free(user.handle, user.id).forEach { checked.remove(it) }
                    val before = people[user.id]?.name
                    if (before != null && before != user.name) {
                        // Only the key was asked about so far.
                        remember(user.id, pin, compared = true, settles = true)
                        doubt(user.id, Doubt.Renamed(before))
                    } else {
                        remember(user.id, pin, compared = true, user = user, settles = true)
                        doubt(user.id, null)
                    }
                } else if (doubt is Doubt.Renamed) {
                    people[user.id]?.pin?.let { remember(user.id, it, user = user); doubt(user.id, null) }
                }
            }
        }
        syncSoon()
        flush()
    }

    /** Goes into a chat with people I was asked about, or says no. */
    suspend fun decide(asked: List<User>, room: Room, yes: Boolean) {
        attempt {
            val talk = talk
            if (talk == null || stop(room) !in listOf(Stop.Invited(asked), Stop.Another(asked))) throw changedMeanwhile
            if (yes) people.choose(asked.map { it.id }.filter { id -> friends.any { it.id == id } })
            talk.decide(room.id, asked.map { it.id }, yes)
            reload()
        }
        // Perhaps somebody else came in meanwhile, who has to be looked at too.
        syncSoon()
        flush()
    }

    /** To compare with the number on their own screen. */
    fun number(user: User, list: String): String? = maybe { Keys.check(user.id, list, null).number }

    /** True once I have read this person's code from their own screen. */
    fun hasMet(id: String): Boolean = people[id]?.met == true && doubts[id] == null

    /** Goes behind the # in my link and QR code. */
    val myFingerprint: String? get() = mine?.fingerprint

    /** Compares what the server says about someone with their code, if there is one, and with
     * what this device knows. Returns the key that the code vouched for. */
    private fun verify(user: User, list: String?, code: Invite.Code?): Pin? {
        val known = people[user.id]
        if (user.id == account) return null
        val wrong = ApiError(1, "この人について、サーバーから届いた情報が食い違っています。相手に、新しい QR コードを見せてもらってください。")
        val expected = code?.fingerprint
        val met = code?.inPerson == true && expected != null
        // Their own screen settles whose ID it is, once the key behind it is checked below.
        val clash = people.contradicts(user.id, user.handle)
        if (user.handle == me?.handle || clash && (!met || (known?.handle ?: user.handle) != user.handle)) throw wrong
        if (known == null && expected == null) return null
        val theirs = if (user.isBot || list == null) throw wrong else maybe { Keys.check(user.id, list, null) } ?: throw wrong
        // The code came from them, the list from the server. They must be about the same key.
        if (expected != null && theirs.fingerprint != expected) throw wrong
        try { Keys.check(user.id, list, known?.pin) } catch (e: KeyError) {
            if (e.word != "changed") throw wrong
            // Only their own screen settles a new key. A link may have been swapped on its way.
            if (!met) throw ApiError(1, "${user.name}さんの設定が、前と変わっています。会って QR コードを読み取るか、トークの画面で確かめてください。")
        }
        val before = known?.name
        if (!met && before != null && before != user.name) throw ApiError(1, "前は「$before」という名前だった人です。会って QR コードを読み取るか、トークの画面で確かめてください。")
        if (expected == null) return null
        if (!met && user.id in people.unsure) return null
        // Only looked at so far. It is remembered when I add them.
        if (!met && people.lost && known == null) return theirs.pin
        if (clash) for (other in people.free(user.handle, user.id)) { doubt(other, Doubt.Mismatch); checked.remove(other) }
        remember(user.id, theirs.pin, met = if (met) true else null, user = user, settles = true)
        doubt(user.id, null)
        checked.remove(user.id)
        // What was waiting for this can go out now.
        if (met) scope.launch { syncSoon(); flush() }
        return theirs.pin
    }

    // Loading

    /** Stays connected until it is cancelled. */
    suspend fun stayConnected() {
        var wait = 1L
        // Nothing goes out before this has looked at what has arrived.
        online = false
        brokenAt = now()
        if (synced && talk?.isStopped == false) maybe { reload() }
        while (true) {
            coroutineContext.ensureActive()
            val token = token ?: break
            try { openVault() } catch (e: Exception) {
                // Nothing may arrive or go out that cannot be kept.
                online = false
                if (!storageFailed) error = e.message
                storageFailed = true
                delay(10_000)
                continue
            }
            val live = Api.Live(token)
            socket = live
            try {
                // The server speaks first once events are being kept for this device.
                live.receive()
                refresh()
                online = true
                sync()
                storageFailed = false
                scope.launch { Push.register() }
                scope.launch { flush() }
                wait = 1
                while (true) receive(live.receive())
            } catch (e: Exception) {
                live.cancel()
                if (BuildConfig.DEBUG && e !is CancellationException) android.util.Log.d("Store", "connection ended", e)
                if (coroutineContext.isActive) {
                    // The sign-in is no longer valid, so trying again cannot help.
                    if ((live.status == 401 || (e as? ApiError)?.status == 401) && token == this.token) end()
                    if (live.status == 403) maybe { loadKeys() }
                    if (vault?.isDamaged == true) startAgain() else if ((e as? KeyError)?.word == "vault" && !storageFailed) {
                        storageFailed = true
                        error = e.message
                    }
                }
            }
            // Another run may have taken over already.
            if (socket === live) {
                if (online) brokenAt = now()
                online = false
            }
            coroutineContext.ensureActive()
            if (this.token == null) break
            delay(wait * 1000)
            wait = minOf(wait * 2, 20)
        }
    }

    suspend fun refresh() {
        val account = account ?: stopped()
        val token = token ?: stopped()
        val turn = ++homesAsked
        try {
            var tries = 0
            while (true) {
                val before = pinWrites
                val asked = now()
                val home: Home = Api.call("GET", "/v1/home", token)
                if (account != this.account) stopped()
                if (home.me.id != account) throw KeyError("bad_list")
                // One that was asked for later is already on screen.
                if (turn < homesUsed) return
                tries += 1
                if (before != pinWrites && tries < 3) continue
                homesUsed = turn
                check(home)
                lastHome = home
                loaded = true
                me = home.me
                friends = home.friends
                // Bots ask nobody. Such a request is made up.
                requests = home.requests.filter { !it.isBot }
                joined = home.joined
                // Live events can overtake this answer.
                val reads = listed.associate { it.id to it.reads }
                listedAt = asked
                listed = home.rooms.map { room -> room.copy(reads = merge(room.reads, reads[room.id])) }
                ready = true
                arrange()
                keepHome()
                break
            }
            // Someone may be at the door of my account.
            loadKeys()
        } catch (e: ApiError) {
            if (e.status == 401 && token == this.token) end()
            // This device is not let in, whatever it thought.
            if (e.status == 403) loadKeys()
            throw e
        }
    }

    private fun merge(a: Map<String, Long>, b: Map<String, Long>?): Map<String, Long> =
        if (b == null) a else (a.keys + b.keys).associateWith { maxOf(a[it] ?: Long.MIN_VALUE, b[it] ?: Long.MIN_VALUE) }

    /** Puts together the list of chats: what the server lists, with what only this device can read. */
    private fun arrange() {
        val me = me ?: return
        val before = rooms.associateBy { it.id }
        // Only the names of friends and of people in chats are compared with what was known before.
        seen = seen + (requests + joined).filter { people[it.id] == null && it.id !in seen }.associateBy { it.id } +
            (listed.flatMap { it.members } + friends).associateBy { it.id }
        val all = ArrayList<Room>()
        for (server in listed) {
            // Their new account has a chat of its own, under the same name.
            var room = server.copy(isEarlier = server.members.any { it.id != me.id && doubts[it.id] == Doubt.Closed(begunAnew = true) })
            val old = before[room.id]
            val chat = chats[room.id]
            if (chat != null) {
                if (chat.left && room.kind == "group") continue
                if (room.kind == "group") {
                    // One that was never finished says nothing to anybody.
                    if (!chat.inside && chat.ask.isEmpty() && chat.last == null) continue
                    if (chat.title == null && chat.people == listOf(me.id) && chat.ask.isEmpty()) continue
                    val members = if (chat.people.isNotEmpty()) chat.people.map { user(it) } else if (chat.ask.isEmpty()) old?.members ?: listOf(me) else listOf(me) + chat.ask.map { user(it) }
                    room = room.copy(title = chat.title ?: "", members = members)
                }
                // What is said before I go in, only the server can count.
                if (chat.inside || chat.ask.isEmpty()) room = room.copy(unread = chat.unread)
                room = room.copy(lastMessage = chat.last)
            } else {
                // Until this device has looked for itself, the list from last time stays.
                if (room.kind == "group") {
                    if (synced || old == null) continue
                    room = room.copy(title = old.title, members = old.members)
                }
                room = room.copy(lastMessage = old?.lastMessage, unread = old?.unread ?: 0)
            }
            room.lastMessage?.let { if ((room.reads[me.id] ?: 0L) >= it.seq) room = room.copy(unread = 0) }
            all += room
        }
        // Someone took me out. What was said until then stays.
        // The secretary's room is no group, also when the server does not mention it.
        for ((id, chat) in chats) if (id != people.desk && !chat.left && chat.last != null && listed.none { it.id == id }) {
            val old = before[id]?.members ?: emptyList()
            all += Room(id, "group", chat.title ?: "", if (old.size > 1) old else listOf(me) + chat.people.filter { it != me.id }.map { user(it) }, emptyMap(), chat.last, 0)
        }
        // Until this device has looked, it does not know whether they are gone.
        if (!synced) all += rooms.filter { old -> old.kind == "group" && all.none { it.id == old.id } && listed.none { it.id == old.id } }
        // Someone is waiting for an answer.
        rooms = all.sortedWith(compareBy<Room> { chats[it.id]?.ask.isNullOrEmpty() }.thenByDescending { it.lastMessage?.createdAt ?: chats[it.id]?.since ?: 0L })
    }

    /** Someone who is or was in a chat. The server is only asked for the name. */
    fun user(id: String): User = me?.takeIf { it.id == id } ?: seen[id] ?: rooms.firstNotNullOfOrNull { r -> r.members.firstOrNull { it.id == id } } ?: User(id, "", "名前の分からない人", "human")

    // What this device keeps

    private fun openVault() {
        val account = account ?: return
        if (vault != null) return
        val opened = Vault.open(account)
        val (vault, state) = opened.vault to opened.state
        this.vault = vault
        keptPlans = state.plans
        keptTasks = state.tasks
        // Could not be read back from a damaged file, but is still known here.
        val lost = if (opened.damaged) outgoing.filter { item -> state.outgoing.none { it.id == item.id } } else emptyList()
        for (item in lost) { maybe { vault.queue(item) }; maybe { vault.hold(item.id) } }
        // Whatever was typed since then is newer.
        // Before anything from the server is judged by it.
        ledger = state.ledger
        savedDrafts = state.drafts
        stickers = maybe { vault.stickers() }.orEmpty()
        maker.restore(maybe { vault.stickerWork(Vault.Work.Talk) }, maybe { vault.stickerWork(Vault.Work.Set) })
        drafts = state.drafts + drafts
        outgoing = state.outgoing + lost.map { it.copy(held = true) }
        if (opened.damaged) error = "この端末の控えが壊れていたか、なくなっていました。読めた分だけ残しましたが、これまでの会話、書きかけの文、送れていなかったメッセージに、欠けがあるかもしれません。"
        val home = if (loaded) null else state.home?.let { maybe { plain.decodeFromString<Home>(it) } }
        if (home != null && home.me.id == account) {
            loaded = true
            me = home.me; friends = home.friends; requests = home.requests; joined = home.joined; rooms = home.rooms
            seen = seen + (home.seen ?: emptyList()).associateBy { it.id }
            // So that they can be shown without their titles, or with them, before the server answers.
            if (!opened.damaged) Reminders.set(plans, tasks)
        }
        showAll()
    }

    /** The file turned out to be damaged. It is set aside already, so this begins a new one. */
    private fun startAgain() {
        talk?.stop()
        vault = null; talk = null
        ready = false; synced = false; messages = emptyMap(); chats = emptyMap()
        thinking = null; queued.clear()
        maybe { openVault() }
    }

    /** The server lists a group that I left until somebody has taken me out. There is nothing to read there. */
    private fun tidyNotices() {
        if (!synced || me == null) return
        val left = chats.filter { it.value.left }.keys
        Push.tidy(myReads - left, left, listedAt)
    }

    /** The home screen as it is now, for the next start without a connection. */
    private fun keepHome() {
        val (vault, me) = vault to me
        if (!ready || vault == null || me == null) return
        val doubtful = (people.unsure + doubts.keys + strangers).toList()
        maybe { vault.keep(Home(me, friends, requests, joined, rooms, emptyMap(), seen = seen.values.toList(), doubtful = doubtful)) }
    }

    private fun saveSoon() {
        if (vault == null || saving != null) return
        saving = scope.launch {
            delay(500)
            saveNow()
        }
    }

    /** Drafts and the home screen are saved a moment after they change, and at once when the app
     * leaves the front. */
    fun saveNow() {
        saving?.cancel()
        saving = null
        val vault = vault ?: return
        for (room in drafts.keys + savedDrafts.keys) {
            val text = drafts[room]
            if (text != savedDrafts[room] && maybe { vault.draft(text ?: "", room) } != null) savedDrafts = if (text == null) savedDrafts - room else savedDrafts + (room to text)
        }
        keepHome()
        checkVault()
    }

    /** Connecting again finds the damage and starts over. */
    private fun checkVault() { if (vault?.isDamaged == true) socket?.cancel() }

    private fun showAll() { for (room in messages.keys + listOfNotNull(openRoom)) show(room) }

    /** Puts what the vault has on screen. */
    private fun show(roomId: String) {
        val vault = vault ?: return
        put(roomId, maybe { vault.page(roomId, shown[roomId] ?: 50) } ?: return checkVault())
    }

    private fun put(roomId: String, page: Vault.Page) {
        messages = messages + (roomId to page.messages)
        // Nobody answers what was taken back meanwhile.
        replying[roomId]?.let { about -> if (page.messages.any { it.id == about.id && it.kind == "unsent" }) replying = replying - roomId }
        hasEarlier = if (page.more) hasEarlier + roomId else hasEarlier - roomId
    }

    fun open(roomId: String?) {
        openRoom = roomId
        if (roomId == null) return
        // Back to where I stopped reading, unless that is very far.
        room(roomId)?.unread?.let { if (it > 30) shown[roomId] = maxOf(shown[roomId] ?: 50, minOf(it, 500) + 20) }
        show(roomId)
        // Otherwise it is marked once everything new has arrived.
        if (online && ready && !syncing) scope.launch { markRead(roomId) }
    }

    fun showEarlier(roomId: String) {
        shown[roomId] = (shown[roomId] ?: 50) + 100
        show(roomId)
    }

    /** Whether a message is on screen now, or could be brought there. */
    fun reach(roomId: String, seq: Long): Boolean {
        if (messages[roomId]?.any { it.seq == seq } == true) return true
        val page = maybe { (vault ?: return false).page(roomId, shown[roomId] ?: 50, seq) } ?: return false.also { checkVault() }
        shown[roomId] = maxOf(50, page.messages.size)
        put(roomId, page)
        return page.messages.any { it.seq == seq }
    }

    /** What a chat should show as soon as it is open. */
    class Jump(val room: String, val seq: Long)
    var jump: Jump? by mutableStateOf(null)

    /** Looks on this device alone: the server cannot read any of it. */
    suspend fun search(words: String): List<Hit> {
        val vault = vault ?: return emptyList()
        val without = listOfNotNull(desk?.id)
        val hits = withContext(Dispatchers.IO) { maybe { vault.search(words, without) } }
        if (hits == null) checkVault()
        return hits.orEmpty().filter { room(it.roomId) != null }
    }

    /** Everything that came while the app was closed is here. */
    val isCaughtUp: Boolean get() = synced && !catchingUp

    /** Fetches everything new in all chats and opens it. */
    private suspend fun sync() {
        if (syncing) { syncAgain = true; return }
        syncing = true
        var failed = false
        catchingUp = !synced
        try {
            do {
                syncAgain = false
                // If my own list is in doubt, this device cannot tell who is who.
                val vault = vault
                val mine = mine
                if (!ready || vault == null || mine == null) return
                try {
                    if (talk?.isStopped == true) talk = null
                    if (talk == null) {
                        val new = vault.talk(token, mine.pin.person, myDevice().secret)
                        if (vault !== this.vault) stopped()
                        talk = new
                    }
                    val talk = talk ?: return
                    val sure = friends.filter { !it.isBot && it.id !in doubts }.map { it.id }
                    val reads = myReads
                    val compared = comparisons
                    val state = talk.sync(Talk.Known(
                        friends = sure.filter { it in people.chosen }, mine = mine.list, direct = partners.filter { it.value !in doubts },
                        pins = people.known.mapValues { it.value.pin.person }, sure = compared,
                        reads = reads, now = now(), box = people.box, desk = deskId, names = names))
                    take(state, vault)
                    // It waits a little for its key before it goes on without the history.
                    failed = state.problem == "server" || state.history == Talk.History.Waiting && state.problem == "wait"
                    history = state.history
                    people.saw(state.codeN ?: 0L)
                    val before = people.told
                    val wrong = people.compare(state.keys ?: emptyMap())
                    // Also those who are new here. Nothing may wait for the server before this is done.
                    val new = (people.told ?: emptyMap()).filter { people[it.key] == null && before?.get(it.key) != it.value }.keys
                    // And those that I have compared on another device: they may be written to after all.
                    val now = comparisons
                    val settled = (now.keys + compared.keys).filter { now[it] != compared[it] }
                    (wrong + new + settled).forEach { checked.remove(it) }
                    if ((wrong + new + settled).isNotEmpty()) lastHome?.let { check(it) }
                    if (comparisons != compared) syncAgain = true
                    silenceLeft()
                    if (vault !== this.vault) stopped()
                    // The device that has added it may not have written its key down yet, and nobody rings for that.
                    failed = failed || friends.any { it.isBot && people[it.id] == null }
                    // Read on another device meanwhile.
                    if (reads != myReads) reload()
                    // Only now does this device know what is there and what was read.
                    tidyNotices()
                } catch (e: Exception) {
                    if (vault === this.vault && (e as? KeyError)?.word == "unreadable") vault.isUnreadable()
                    // Whoever asked for another round was told that it would come. Connecting again does that.
                    if (syncAgain) {
                        syncAgain = false
                        socket?.cancel()
                    }
                    if (vault === this.vault) throw e else stopped()
                }
            } while (syncAgain)
        } finally {
            syncing = false
            catchingUp = false
        }
        // What waited for somebody's key need not wait for its next try.
        if (waitingFor.isNotEmpty()) scope.launch { flush() }
        val last = looking
        looking = null
        if (failed) {
            val wait = lookingWait
            lookingWait = minOf(wait * 2, 60)
            looking = scope.launch {
                delay(wait * 1000)
                syncSoon()
            }
        } else lookingWait = 5
        // This may be running in there, so it comes last.
        last?.cancel()
    }

    /** The server goes on counting me in a group until somebody else has taken me out. */
    private suspend fun silenceLeft() {
        for (room in listed) if (room.kind == "group" && room.muted != true && chats[room.id]?.left == true) maybe { mute(room.id, true) }
    }

    suspend fun mute(id: String, yes: Boolean) {
        Api.call<Empty>(if (yes) "PUT" else "DELETE", "/v1/rooms/$id/mute", token)
        listed = listed.map { if (it.id == id) it.copy(muted = yes) else it }
        arrange()
        saveSoon()
    }

    /** The other one in every chat between two people. */
    private val partners: Map<String, String> get() = listed.filter { it.kind == "direct" && it.id !in strangers }
        .mapNotNull { room -> room.members.firstOrNull { it.id != me?.id }?.let { room.id to it.id } }.toMap()

    private val myReads: Map<String, Long> get() = listed.associate { it.id to (it.reads[me?.id ?: ""] ?: 0L) }

    /** The same without asking the server. */
    private suspend fun reload() {
        val talk = talk ?: stopped()
        val vault = vault ?: stopped()
        take(talk.overview(myReads), vault)
    }

    private fun take(state: Talk.State, vault: Vault) {
        if (vault !== this.vault) stopped()
        chats = state.rooms
        synced = true
        state.ledger?.takeIf { it != ledger }?.let { new ->
            val unlisted = { l: Talk.Ledger? -> l?.faults.orEmpty().filter { it.kind == Talk.Ledger.Kind.Person }.map { it.account }.toSet() }
            val changed = (unlisted(ledger) - unlisted(new)) + (unlisted(new) - unlisted(ledger))
            ledger = new
            changed.forEach { checked.remove(it) }
            if (changed.isNotEmpty()) lastHome?.let { check(it) }
        }
        // The server's word is not enough to remember it for good. This device has looked inside.
        namedDesk?.let { named ->
            val chat = chats[named]
            if (people.desk == null && chat != null && chat.inside && chat.people == listOf(account) && chat.ask.isEmpty() && chat.title == null) people.rememberDesk(named)
        }
        val waiting = vault.outgoing()
        // Whichever way a request got out, also one whose connection broke while it was being sent.
        val arrived = outgoing.filter { item -> item.roomId == deskId && !item.held && waiting.none { it.id == item.id } }
        outgoing = waiting
        for (item in arrived) {
            written[item.id] = item.createdAt
            scope.launch { answer(item.id) }
        }
        showAll()
        arrange()
        Reminders.set(plans, tasks)
        // Where I want no notice, nothing rings either.
        Calls.look(rooms.filter { it.kind == "direct" && it.muted != true && stop(it) == null }.mapNotNull { chats[it.id]?.call })
        saveSoon()
        openRoom?.let { scope.launch { markRead(it) } }
    }

    /** For what a live event announced. If it fails, connecting again catches up. */
    private suspend fun syncSoon() { try { sync() } catch (_: CancellationException) {} catch (_: Exception) { socket?.cancel() } }

    private fun receive(text: String) {
        val event = maybe { snake.decodeFromString<LiveEvent>(text) } ?: return
        val roomId = event.roomId ?: ""
        val userId = event.userId ?: ""
        when (event.type) {
            "envelope" -> {
                typing = typing - roomId
                scope.launch { syncSoon() }
            }
            "read" -> {
                val seq = event.seq ?: return
                if (listed.none { it.id == roomId }) return
                listed = listed.map { if (it.id == roomId) it.copy(reads = merge(it.reads, mapOf(userId to seq))) else it }
                arrange()
                // Read only in part, on another device.
                if (userId == me?.id) scope.launch {
                    if ((room(roomId)?.unread ?: 0) > 0) maybe { reload() }
                    tidyNotices()
                }
                saveSoon()
            }
            "signal" -> Calls.heard(event.call ?: return, event.bytes ?: return)
            "typing" -> {
                val room = room(roomId) ?: return
                if (room.isSecretary) return
                val shown = Typing(userId, now() + 5000)
                typing = typing + (roomId to shown)
                scope.launch {
                    delay(5000)
                    if (typing[roomId] === shown) typing = typing - roomId
                }
            }
            else -> scope.launch {
                try { refresh() } catch (_: CancellationException) { return@launch } catch (_: Exception) {
                    socket?.cancel()
                    return@launch
                }
                syncSoon()
                flush()
            }
        }
    }

    // Talking

    /** What I am writing an answer to, by room. */
    var replying: Map<String, Message> by mutableStateOf(emptyMap())
        private set
    fun reply(message: Message) { replying = replying + (message.roomId to message) }
    fun stopReplying(roomId: String) { replying = replying - roomId }

    /** What was typed, as an answer if it is one. */
    fun say(text: String, roomId: String) {
        val about = replying[roomId]
        if (send(if (about == null) text else plain.encodeToString(NewReply(about.clientId, about.senderId, text)), roomId, if (about == null) "" else NewReply.KIND)) stopReplying(roomId)
    }

    @Serializable private class React(val to: String, val of: String, val emoji: String?)
    /** `null` takes the last one back. */
    suspend fun react(emoji: String?, message: Message) = attempt { post("react", React(message.clientId, message.senderId, emoji), message.roomId) }

    /** Erases it on every device that hears of it. */
    suspend fun unsend(message: Message) = attempt {
        post("unsend", mapOf("to" to message.clientId), message.roomId)
        // Without its key nobody can open the picture any more. The server need not keep it either.
        message.file?.let { file -> maybe { Api.call<Empty>("DELETE", "/v1/mls/rooms/${message.roomId}/files/$file", token) } }
    }

    /** Kept on this device before anything else, so that it cannot get lost on the way. */
    fun send(body: String, roomId: String, kind: String = ""): Boolean {
        if (roomId == desk?.id && body.points > MOST_ASKED) { error = TOO_LONG; return false }
        val item = Outgoing(UUID.randomUUID().toString(), roomId, body, now(), kind = kind)
        try {
            openVault()
            (vault ?: throw KeyError("vault")).queue(item)
        } catch (e: Exception) {
            checkVault()
            error = e.message
            return false
        }
        outgoing = outgoing + item
        if (kind != Sticker.KIND) {
            savedDrafts = savedDrafts - roomId
            drafts = drafts - roomId
        }
        scope.launch { flush() }
        scope.launch { Reminders.askOnce() }
        return true
    }

    /** Whatever is being written stays there. */
    fun send(sticker: Sticker, roomId: String) = send(sticker.body, roomId, Sticker.KIND)

    val hasUnsent: Boolean get() = outgoing.isNotEmpty() || drafts.values.any { it.isNotEmpty() }

    fun retry(item: Outgoing) {
        val new = Outgoing(UUID.randomUUID().toString(), item.roomId, item.body, now(), kind = item.kind)
        val vault = vault ?: return
        if (outgoing.none { it.id == item.id }) return
        try { vault.renew(item.id, new.id, new.createdAt) } catch (e: Exception) {
            checkVault()
            error = e.message
            return
        }
        outgoing = outgoing.map { if (it.id == item.id) new else it }
        scope.launch { flush() }
    }

    fun discard(item: Outgoing) {
        try {
            vault?.discard(item.id)
            outgoing = outgoing.filter { it.id != item.id }
        } catch (e: Exception) {
            checkVault()
            error = e.message
        }
    }

    /** Leaves it to the person whether to send this. It may turn out to have arrived. */
    private suspend fun hold(item: Outgoing) {
        try {
            if (talk?.hold(item.id) == false) {
                // Too old to be asked about by itself, but it has a button.
                if (item.roomId == deskId) written[item.id] = item.createdAt
                outgoing = outgoing.filter { it.id != item.id }
                return
            }
        } catch (_: Exception) {
            maybe { vault?.hold(item.id) }
            checkVault()
        }
        outgoing = outgoing.map { if (it.id == item.id) it.copy(held = true) else it }
    }

    /** Sends what is waiting, in order. The same id is used every time, so no message is ever
     * stored twice, even if the app was killed before it heard the answer. */
    private suspend fun flush(wait: Long = 5) {
        // Offline, nobody can tell which of these have arrived already.
        val vault = vault ?: return
        val talk = talk ?: return
        if (!ready || !online || !synced || flushing) return
        flushing = true
        try {
            // A chat that has to wait does not hold up the others.
            val stuck = HashSet<String>()
            while (true) {
                val item = outgoing.firstOrNull { !it.held && it.roomId !in stuck } ?: break
                if (item.isOld) {
                    // It may have arrived. The next look will tell.
                    if (chats[item.roomId]?.behind == true) { stuck += item.roomId; continue }
                    hold(item)
                    error = "時間がたったため、送っていないメッセージがあります。送るかどうかを選んでください。" + (waitingFor[item.roomId]?.let { "（$it）" } ?: "")
                    continue
                }
                try {
                    trust(item.roomId)
                    talk.send(item.id, item.body, item.roomId, partners[item.roomId], kind = item.kind, desk = item.roomId == deskId)
                    if (vault !== this.vault) return
                    waitingFor = waitingFor - item.roomId
                    partners[item.roomId]?.let { maybe { people.choose(listOf(it)) } }
                    // This also asks about it, if it is for the secretary.
                    reload()
                    outgoing = outgoing.filter { it.id != item.id }
                    // If this phone breaks now, nobody else has what I just wrote.
                    keepSoon(talk)
                } catch (e: Exception) {
                    if (vault !== this.vault || e is CancellationException) return
                    if ((e as? KeyError)?.word == "unreadable") {
                        vault.isUnreadable()
                        return checkVault()
                    }
                    val refused = (e as? ApiError)?.let { it.status == 1 || it.status in 400..<500 && it.status !in listOf(401, 408, 429) } == true
                    if (refused || (e as? TalkError)?.passes == false) {
                        hold(item)
                        if ((e as? TalkError)?.word == "changed") maybe { reload() }
                        error = e.message
                        continue
                    }
                    // Not refused, only not delivered yet.
                    if (e !is TalkError) break
                    val why = when (e.word) {
                        "unproven" -> "相手の鍵を確かめています"
                        "not_ready" -> if (isWithBot(item.roomId)) "ボットが動くと送れます" else "相手がアプリを開くと送れます"
                        "wait" -> if (isWithBot(item.roomId)) "ボットが動くと送れます" else if (partners[item.roomId] == null) "トークの準備をしています" else "相手がアプリを開くと送れます"
                        else -> null
                    }
                    waitingFor = if (why == null) waitingFor - item.roomId else waitingFor + (item.roomId to why)
                    stuck += item.roomId
                    // Whom to ask about shows in the chat.
                    if (e.word == "ask" || e.word == "changed") maybe { reload() }
                }
            }
        } finally {
            flushing = false
            // Signed in again meanwhile: the new queue asked in vain.
            if (this.vault !== vault) scope.launch { flush() }
        }
        if (outgoing.none { !it.held }) return
        val last = retrying
        retrying = scope.launch {
            delay(wait * 1000)
            flush(minOf(wait * 2, 60))
        }
        last?.cancel()
    }

    private fun keepSoon(talk: Talk) {
        val mine = mine ?: return
        scope.launch { maybe { talk.keep(mine.list, people.box) } }
    }

    suspend fun markRead(roomId: String) {
        val last = messages[roomId]?.lastOrNull() ?: return
        val me = me ?: return
        if (openRoom != roomId || listed.none { it.id == roomId } || (room(roomId)?.reads?.get(me.id) ?: 0L) >= last.seq) return
        maybe { Api.call<Empty, _>("POST", "/v1/rooms/$roomId/read", token, mapOf("seq" to last.seq)) }
    }

    @Serializable private class SayTyping(val type: String, val roomId: String)
    fun sayTyping(roomId: String) {
        if (now() - lastTyping <= 3000) return
        lastTyping = now()
        socket?.send(snake.encodeToString(SayTyping("typing", roomId)))
    }

    // People

    suspend fun invite(renew: Boolean): Invite = Api.call(if (renew) "DELETE" else "GET", "/v1/invite", token)

    @Serializable private class Looked(val user: User, val status: Found.Status, val list: String? = null)
    suspend fun lookUp(source: Found.Source): Found {
        val path = when (source) {
            is Found.Source.Id -> "/v1/users/${java.net.URLEncoder.encode(source.id, "UTF-8").replace("+", "%20")}"
            is Found.Source.ByInvite -> "/v1/invites/${source.code.id}"
        }
        val reply: Looked = Api.call("GET", path, token)
        if (source is Found.Source.Id && reply.user.handle != source.id.trim().trimStart('@').lowercase()) throw ApiError(1, "探した ID とは別の人の情報が届きました。安全のため、表示しません。")
        return Found(source, reply.user, reply.status, verify(reply.user, reply.list, (source as? Found.Source.ByInvite)?.code))
    }

    /** True when we are friends now, false when the other person has to answer first. */
    suspend fun add(found: Found): Boolean {
        val id = found.user.id
        people.show(found.user)
        val reply: Map<String, String> = when (val source = found.source) {
            is Found.Source.Id -> Api.call("POST", "/v1/friends", token, mapOf("handle" to found.user.handle))
            is Found.Source.ByInvite -> Api.call("POST", "/v1/invites/${source.code.id}/accept", token)
        }
        vouched += id
        people.choose(listOf(id))
        if (people[id] == null) found.pin?.let { remember(id, it, user = found.user) }
        // An earlier refresh did not know yet that they are vouched for.
        checked.remove(id)
        refresh()
        return reply["status"] == "accepted"
    }

    fun directRoom(id: String): Room? = rooms.firstOrNull { r -> r.kind == "direct" && r.members.any { it.id == id } }

    /** Someone else had this ID when I knew them, or somebody pretends to be them. */
    fun isAnew(user: User): Boolean = people[user.id] == null && (people.handleOf(user.id) ?: user.handle) == user.handle && people.contradicts(user.id, user.handle)

    suspend fun accept(user: User) {
        try { people.show(user) } catch (e: KeyError) { error = e.message; return }
        vouched += user.id
        // I was asked whether it is them. Whoever had the ID before is in doubt from now on.
        if (isAnew(user)) maybe { people.free(user.handle, user.id) }?.forEach { checked.remove(it) }
        maybe { people.choose(listOf(user.id)) }
        change("POST", "/v1/friends/${user.id}/accept")
    }

    suspend fun remove(user: User) {
        Api.call<Empty>("DELETE", "/v1/friends/${user.id}", token)
        maybe { people.choose(listOf(user.id), false) }
        maybe { refresh() }
    }

    suspend fun seen(user: User) = change("DELETE", "/v1/joined/${user.id}")

    // Bots

    val bots: List<User> get() = friends.filter { it.isBot }

    private fun isWithBot(roomId: String): Boolean = room(roomId)?.members?.any { it.isBot } == true

    @Serializable private class NewBot(val name: String, val list: String, val greeting: String)
    @Serializable private class BotId(val id: String)
    /** Lets in the bot whose screen I have read. Safe to repeat with the same code.
     * Returns the chat with it. */
    suspend fun addBot(code: String, name: String): String? {
        val (me, mine) = me to mine
        if (!ready || !online || me == null || mine == null) throw connecting
        val bot = Keys.bot(code, me.id, mine.pin.person)
        // Known before the server says anything about it.
        remember(bot.id, bot.list.pin, met = true, name = name, settles = true)
        val reply: BotId = Api.call("POST", "/v1/bots", token, NewBot(name, bot.list.list, bot.greeting))
        if (reply.id != bot.id) throw KeyError("bad_list")
        checked.remove(bot.id)
        refresh()
        return directRoom(bot.id)?.id
    }

    // Groups

    /** Something in a chat that is on record for everyone there. */
    private suspend fun act(work: suspend (Talk) -> Unit) {
        val talk = talk
        if (!ready || !online || talk == null) throw connecting
        try { work(talk) } catch (e: TalkError) {
            throw if (e.word == "not_ready") ApiError(1, "まだこのアプリを新しくしていない人がいます。その人がアプリを開いてから、もう一度お試しください。") else e
        }
        refresh()
        sync()
    }

    /** Whoever comes into a group reads what everybody writes there. */
    private fun areSure(members: List<String>) {
        if (members.any { it in doubts || it in people.unsure }) throw ApiError(1, "まだ確かめていない人がいます。その人とのトークを開いて、確かめてください。")
    }

    /** Pass the same [id] when trying again, so that there is only one group. */
    suspend fun createGroup(id: String, title: String, members: List<String>) {
        areSure(members)
        people.choose(members)
        act { it.create(id, title, members) }
    }

    suspend fun rename(room: Room, title: String) {
        trust(room.id)
        act { it.send(UUID.randomUUID().toString(), title, room.id, null, kind = "title") }
    }

    suspend fun add(members: List<String>, room: Room) {
        trust(room.id)
        areSure(members)
        people.choose(members)
        act { it.change(room.id, add = members) }
    }

    suspend fun remove(user: User, room: Room) {
        // A doubt about them is a reason to take them out, not to keep them.
        if ((stop(room) as? Stop.Person)?.user != user) trust(room.id)
        act { it.change(room.id, remove = listOf(user.id)) }
    }

    /** Takes a group that I was removed from off this device. */
    suspend fun forget(room: Room) {
        (talk ?: throw connecting).forget(room.id)
        drafts = drafts - room.id
        messages = messages - room.id
        reload()
        // Now my other devices and the copy at the server.
        syncSoon()
    }

    suspend fun leave(room: Room) {
        act { it.leave(room.id) }
        outgoing.filter { it.roomId == room.id }.forEach { discard(it) }
        photos = photos.filter { it.roomId != room.id }
        drafts = drafts - room.id
    }

    @Serializable private class ShownMessage(val body: String, val createdAt: Long)
    @Serializable private class Report(val userId: String, val roomId: String, val reason: String, val messages: List<ShownMessage>)
    /** Nothing but the chosen messages is shown to anybody. */
    suspend fun report(user: User, room: Room, reason: String, messages: List<Message>) {
        Api.call<Empty, _>("POST", "/v1/reports", token, Report(user.id, room.id, reason, messages.map { ShownMessage(it.words, it.createdAt) }))
    }

    // Polls and plans

    /** From today on, in all chats I am in. */
    val plans: List<Plan> get() {
        val today = LocalDate.now().atStartOfDay(ZoneId.systemDefault()).toInstant().toEpochMilli()
        return rooms.flatMap { room ->
            if (stop(room) == Stop.Out) emptyList() else ((if (synced) chats[room.id]?.plans else keptPlans[room.id]) ?: emptyList())
                .mapNotNull { card -> card.at?.takeIf { it >= today }?.let { Plan(room.id, card, it) } }
        }.sortedWith(compareBy({ it.date }, { it.id }))
    }

    @Serializable private class Poll(val title: String, val options: List<String>)
    @Serializable private class NewPlan(val title: String, val at: Long)
    @Serializable private class PlanSet(val card: String, val title: String, val at: Long)
    @Serializable private class Vote(val card: String, val choice: Int?)

    /** [tries]: a new id for each time that 送信 was tapped, this time included. */
    suspend fun postPoll(title: String, options: List<String>, room: String, tries: List<String>) = post("poll", Poll(title, options), room, tries)

    suspend fun postPlan(title: String, at: Long, room: String, tries: List<String>) {
        post("plan", NewPlan(title, at), room, tries)
        Reminders.ask()
    }

    /** Changes a plan, or turns a poll into one. */
    suspend fun setPlan(card: Card, title: String, at: Long, room: String, tries: List<String>) {
        post("plan_set", PlanSet(card.id, title, at), room, tries)
        Reminders.ask()
    }

    suspend fun vote(choice: Int?, card: Card, room: String) = attempt { post("vote", Vote(card.id, choice), room) }

    suspend fun cancel(card: Card, room: String) = attempt { post("card_cancel", mapOf("card" to card.id), room) }

    private suspend inline fun <reified What> post(kind: String, what: What, room: String, tries: List<String> = listOf(UUID.randomUUID().toString())) =
        // The same words for the same thing, to recognise it when it is tried again.
        postText(kind, plain.encodeToString(what), room, tries)

    /** An error means that it has not gone out and will not either, or that this is not known yet. */
    private suspend fun postText(kind: String, text: String, room: String, tries: List<String>) {
        trust(room)
        val (talk, vault) = talk to vault
        if (!online || talk == null || vault == null) throw connecting
        talk.send(tries.last(), text, room, partners[room], kind = kind, tried = tries.dropLast(1), desk = room == deskId)
        if (vault !== this.vault) return
        keepSoon(talk)
        partners[room]?.let { maybe { people.choose(listOf(it)) } }
        // It is out, whatever happens now.
        maybe { reload() }
    }

    /** That a call begins, or how it ended. The same [id] again is the same message. */
    suspend fun sayCall(kind: String, id: String, text: String, room: String) = postText(kind, text, room, listOf(id))

    // Photos

    fun send(picture: Picture, room: String) { photos = photos + SendingPhoto(room, picture); sendPhotos() }
    fun retry(item: SendingPhoto) { change(item.id) { it.copy(held = false) }; sendPhotos() }
    fun discard(item: SendingPhoto) {
        val last = photos.firstOrNull { it.id == item.id } ?: return
        photos = photos.filter { it.id != item.id }
        scope.launch { takeBack(last) }
    }
    /** Nobody will ever ask for its file. Once its message was tried, that may have arrived after all, and then it is needed. */
    private suspend fun takeBack(item: SendingPhoto) {
        val sealed = item.sealed ?: return
        if (item.tries.isEmpty()) maybe { Api.call<Empty>("DELETE", "/v1/mls/rooms/${item.roomId}/files/${sealed.photo.file}", token) }
    }
    private fun change(id: String, work: (SendingPhoto) -> SendingPhoto) { photos = photos.map { if (it.id == id) work(it) else it } }

    /** One after another, in the order they were chosen. */
    private fun sendPhotos() {
        if (sendingPhotos) return
        sendingPhotos = true
        scope.launch {
            try {
                while (true) {
                    val next = photos.firstOrNull { !it.held } ?: break
                    try { send(next) } catch (e: Exception) {
                        ensureActive()
                        // Without a connection, the others would only fail as well.
                        val isOffline = (e as? ApiError)?.status == 0
                        val isHere = photos.any { it.id == next.id }
                        photos = photos.map { if (it.id == next.id || isOffline) it.copy(held = true) else it }
                        if (isHere && e !is CancellationException) error = (e as? Trouble)?.message ?: if (next.title == null) "写真を送れませんでした。" else "スタンプを送れませんでした。"
                    }
                }
            } finally { sendingPhotos = false }
        }
    }

    private suspend fun send(item: SendingPhoto) {
        trust(item.roomId)
        val sealed = item.sealed ?: withContext(Dispatchers.Default) { Vault.seal(item.picture.jpeg, item.picture.width, item.picture.height) }.also { new -> change(item.id) { it.copy(sealed = new) } }
        if (!item.isAtServer) {
            Api.bytes("PUT", "/v1/mls/rooms/${item.roomId}/files/${sealed.photo.file}", token, sealed.data)
            change(item.id) { it.copy(isAtServer = true) }
        }
        // Taken back, or signed out, in the meantime.
        if (photos.none { it.id == item.id }) return takeBack(item.copy(sealed = sealed))
        val tries = item.tries + UUID.randomUUID().toString()
        change(item.id) { it.copy(tries = tries) }
        withContext(Dispatchers.IO) { Photos.keep(sealed.data, sealed.photo.file) }
        if (item.title == null) post("photo", sealed.photo, item.roomId, tries)
        else post(Sticker.KIND, Sticker.Own(title = item.title, picture = sealed.photo), item.roomId, tries)
        photos = photos.filter { it.id != item.id }
    }

    // Stickers of my own

    fun allowStickerAi(yes: Boolean) { stickerAiAllowed = yes; account?.let { Place.set("stickerAi:$it", yes) } }

    private inline fun <T> kept(work: (Vault) -> T): T? = try { work(vault ?: throw KeyError("vault")) } catch (e: Exception) { checkVault(); error = e.message; null }
    fun picture(of: OwnSticker, plain: Boolean = false): ByteArray? = maybe { vault?.sticker(of.id, plain) }
    /** [plain]: without the words, if that is known. */
    fun keep(title: String, picture: ByteArray, plain: ByteArray?): Boolean = kept { it.keepSticker(title, picture, plain); stickers = it.stickers() } != null
    fun drop(sticker: OwnSticker) { kept { it.dropSticker(sticker.id); stickers = it.stickers() } }
    fun send(sticker: OwnSticker, room: String) {
        val png = kept { it.sticker(sticker.id, false) } ?: return
        photos = photos + SendingPhoto(room, Picture.sticker(png) ?: return, title = sticker.title)
        sendPhotos()
    }
    /** One that I sent, perhaps with another phone. */
    suspend fun keep(message: Message) = attempt {
        val drawn = message.drawn ?: return@attempt
        val png = Photos.jpeg(drawn.picture, message.roomId, token)
        if (Drawing.decode(png) != null) keep(drawn.title, png, null)
    }
    suspend fun aboutStickers(): StickerMaker.About = Api.call("GET", "/v1/stickers", token)
    fun keepWork(of: Vault.Work, text: String?): Boolean = kept { it.keepStickerWork(of, text) } != null
    suspend fun order(order: StickerSet.Asked) { Api.call<Empty, _>("POST", "/v1/stickers/sets", token, order) }
    suspend fun progress(id: String): StickerSet.Progress = Api.call("GET", "/v1/stickers/sets/$id", token)
    suspend fun fetchSticker(id: String, n: Int): ByteArray = Api.bytes("GET", "/v1/stickers/sets/$id/$n", token, null)
    suspend fun clearSet(id: String) { Api.call<Empty>("DELETE", "/v1/stickers/sets/$id", token) }

    // The AI

    /** The room with the secretary, which only my own devices are in. */
    val desk: Room? get() = rooms.firstOrNull { it.isSecretary && it.id == deskId } ?: rooms.firstOrNull { it.isSecretary }
    private val deskId: String? get() = people.desk ?: namedDesk
    /** What the server says it is, until this device has looked inside. */
    private var namedDesk: String? = null
    /** The request that this device is asking about right now. */
    var thinking: String? by mutableStateOf(null)
        private set
    /** Those that wait for it, with the chat that I chose for them. */
    private val queued = ArrayList<Pair<String, Room?>>()
    /** What each chat was last told about, since the app started. */
    private val told = HashMap<String, List<Line>>()
    /** When I wrote those that had to wait for a connection. The room only knows when they arrived. */
    private val written = HashMap<String, Long>()
    /** Goes up when the person was asked whether this app may remind them. */
    var remindersAsked by mutableIntStateOf(0)
        private set

    fun nameOfRoom(id: String): String = room(id)?.name(me?.id ?: "") ?: "なくなったトーク"

    val tasks: List<UserTask> get() = desk?.let { if (synced) chats[it.id]?.tasks else keptTasks[it.id] } ?: emptyList()

    @Serializable private class Tick(val task: String, val done: Boolean)
    /** Ticks a task off. `false` takes that back, or takes on one that was only proposed. */
    suspend fun finish(task: String, done: Boolean = true): Boolean {
        var worked = false
        attempt {
            val desk = desk ?: return@attempt
            post("task_done", Tick(task, done), desk.id)
            worked = true
        }
        return worked
    }

    @Serializable data class Line(val me: Boolean, val who: String = "", val at: Long, val offset: Int = offset(at), val text: String)

    companion object {
        fun ifPossible(): Store? = maybe { Store() }

        /** The most of one chat that is ever shown to it. */
        const val SHOWN_AT_MOST = 50
        /** And of all texts together, in characters. The server takes a little more. */
        private const val MOST_TEXT = 40_000
        /** Of what the two of us said, and of one request. */
        private const val MOST_ASKED = 15_000
        private const val TOO_LONG = "文が長すぎます。1万5千文字までに分けて、もう一度お書きください。"

        private val String.points: Int get() = codePointCount(0, length)

        /** How far the clock here runs ahead of UTC at that moment, in minutes. */
        fun offset(at: Long): Int = java.util.TimeZone.getDefault().getOffset(at) / 60_000

        /** The time on the clock here. Only this device knows when that is. */
        private fun moment(due: String): Long? =
            // Also when the clocks jump over that very hour.
            maybe { LocalDateTime.parse(due).atZone(ZoneId.systemDefault()).toInstant().toEpochMilli() }?.takeIf { it >= 0 }
    }

    /** The newest ones that fit. */
    private fun fitting(lines: List<Line>, most: Int): List<Line> {
        var left = most
        return lines.takeLastWhile { left -= it.text.points + it.who.points; left >= 0 }
    }

    private fun newest(room: Room): List<Line> {
        val said = (vault ?: stopped()).page(room.id, 200).messages.filter { it.isSaid && it.words.isNotBlank() }
        val lines = said.takeLast(SHOWN_AT_MOST).map { Line(it.senderId == me?.id, user(it.senderId).name, it.createdAt, text = it.words) }
        val some = fitting(lines, MOST_TEXT)
        if (some.isEmpty()) throw ApiError(1, if (lines.isEmpty()) "このトークには、渡せる会話がまだありません。" else "いちばん新しい発言が長すぎるため、AI に渡せません。")
        return some
    }

    /** Everyone in the chat hears of it before anything goes out. If they cannot be told, nothing does. */
    private suspend fun showToAi(room: Room): List<Line> {
        val vault = vault
        if (!online || !synced || vault == null) throw connecting
        val lines = newest(room)
        // Once is enough for exactly the same. Anything may have changed in what was said before.
        if (told[room.id] != lines) {
            post("shown", mapOf("count" to lines.size), room.id)
            if (vault !== this.vault) stopped()
            told[room.id] = lines
        }
        return lines
    }

    enum class Assist(val word: String) { Replies("replies"), Summary("summary") }
    @Serializable private class AssistInput(val what: String, val offset: Int, val chat: List<Line>)
    @Serializable private class AssistReply(val items: List<String>? = null, val text: String? = null)

    /** Ideas for a reply, or the summary as the only item. */
    suspend fun assist(what: Assist, room: Room): List<String> {
        if (!aiAllowed) stopped()
        val chat = showToAi(room)
        // I may have changed my mind while the others were being told.
        if (!aiAllowed) stopped()
        val reply: AssistReply = Api.call("POST", "/v1/assist", token, AssistInput(what.word, offset(now()), chat))
        return reply.items ?: listOf(reply.text ?: "")
    }

    /** Asks the secretary about something that I have written there. One after another, so that each
     * is asked knowing what came of those before it. */
    suspend fun answer(request: String, room: Room? = null) {
        if (!aiAllowed) return
        if (thinking != null) {
            if (thinking != request && queued.none { it.first == request }) queued += request to room
            return
        }
        thinking = request
        val vault = vault
        var worked = false
        try {
            ask(request, room)
            worked = true
        } catch (e: Exception) {
            if (vault === this.vault && e !is CancellationException) error = e.message
        }
        // Signed out meanwhile, and perhaps in again. Whatever waits now belongs to somebody else.
        if (vault !== this.vault) return
        thinking = null
        // Whatever went wrong would go wrong again. They all show a button now.
        if (!worked) queued.clear()
        if (queued.isNotEmpty()) queued.removeAt(0).let { (next, shown) -> answer(next, shown) }
    }

    @Serializable private class OpenTask(val title: String, val dueAt: Long?, val offset: Int?)
    @Serializable private class DeskInput(val what: String, val offset: Int, val name: String, val said: List<Line>, val tasks: List<OpenTask>, val chat: List<Line>?, val first: String?, val heard: Boolean)
    @Serializable private class DeskReply(val text: String, val draft: String? = null, val tasks: List<New>, val done: List<Int>, val wantsChat: Boolean) {
        @Serializable class New(val title: String, val due: String? = null)
    }
    /** As it is kept in the room. The names are those that `vault::desk` reads. */
    @Serializable private class KeptAnswer(val to: String, val text: String, val draft: String?, val tasks: List<New>, val done: List<String>,
                                           @SerialName("wants_chat") val wantsChat: Boolean, val used: Message.Answer.Used?, val heard: Boolean) {
        @Serializable class New(val title: String, @SerialName("due_at") val dueAt: Long?)
    }

    private suspend fun ask(request: String, room: Room?) {
        val desk = desk ?: stopped()
        val me = me ?: stopped()
        val vault = vault ?: stopped()
        // Everything that shows a button is within what is on screen.
        val page = vault.page(desk.id, maxOf(200, (shown[desk.id] ?: 50) + 50)).messages
        val at = page.indexOfFirst { it.isText && it.clientId == request }
        if (at < 0) throw ApiError(1, "この依頼は古いため、もう一度お書きください。")
        fun answers(id: String): List<Message> = page.filter { it.answer?.to == id }
        fun words(a: Message.Answer): String = (listOf(a.text) + listOfNotNull(a.draft?.let { "（下書き）$it" }) +
            a.tasks.map { "（${if (it.state == Message.Answer.State.Proposed) "用事の候補" else "登録した用事"}）${it.title}" }).joinToString("\n")
        // Another device was faster.
        if (answers(request).any { room == null || it.answer?.wantsChat == false }) return
        if (page[at].body.points > MOST_ASKED) throw ApiError(1, TOO_LONG)
        fun time(m: Message) = minOf(m.createdAt, written[m.clientId] ?: Long.MAX_VALUE)
        val mine = Line(true, at = time(page[at]), text = page[at].body)
        // Each with its answer behind it, wherever that stands. What has none yet is asked by itself.
        val pairs = page.take(at).filter { it.isText }.map { it to answers(it.clientId) }.filter { it.second.isNotEmpty() }
            // The one that was given last stands right before this request.
            .sortedBy { it.second.last().seq }
        // What it said about a chat may repeat what others want. Only what I answer right away is
        // passed on, and then nothing that comes of it counts before I say so.
        val last = pairs.lastOrNull()?.second?.last()
        val isRecent = last != null && mine.at - last.createdAt < 10 * 60_000
        val before = pairs.flatMap { (m, said) ->
            listOf(Line(true, at = time(m), text = m.body)) + said.mapNotNull { a ->
                a.answer?.let { Line(false, at = a.createdAt, text = if (!it.isFromChat || a.id == last?.id && isRecent) words(it) else "（選んでもらったトークについて答えました）") }
            }
        }
        val said = fitting(before.takeLast(30), MOST_ASKED - mine.text.points) + mine
        val heard = said.size > 1 && isRecent && last.answer?.isFromChat == true
        val open = tasks.take(100)
        // Settled before showing anything to anybody.
        val chat = room?.let { showToAi(it) }
        if (!aiAllowed || vault !== this.vault) stopped()
        val reply: DeskReply = Api.call("POST", "/v1/assist", token, DeskInput(
            "desk", offset(now()), me.name, said, open.map { t -> OpenTask(t.title, t.dueAt, t.dueAt?.let { offset(it) }) }, chat,
            answers(request).lastOrNull()?.answer?.let { a -> words(a).let { it.substring(0, it.offsetByCodePoints(0, minOf(it.points, 4000))) } }, heard))
        // What others wrote must not make any task of mine go away.
        val done = if (chat == null && !heard) reply.done.mapNotNull { open.getOrNull(it)?.id } else emptyList()
        val answer = KeptAnswer(request, reply.text, reply.draft, reply.tasks.map { t -> KeptAnswer.New(t.title, t.due?.let { moment(it) }) }, done,
            reply.wantsChat, room?.let { Message.Answer.Used(it.id, chat?.size ?: 0) }, heard)
        deliver(plain.encodeToString(answer), desk.id, vault)
        if (chat == null && !heard && reply.tasks.any { it.due != null }) scope.launch {
            Reminders.ask()
            remindersAsked += 1
        }
    }

    /** The answer is here and was paid for, so a moment without a connection does not cost it. */
    private suspend fun deliver(answer: String, room: String, vault: Vault) {
        val end = now() + 120_000
        val tries = ArrayList<String>()
        while (true) {
            if (vault !== this.vault) stopped()
            try {
                if (!online || !synced) throw connecting
                tries += UUID.randomUUID().toString()
                return postText("answer", answer, room, tries.toList())
            } catch (e: Exception) {
                val passes = when (e) {
                    is ApiError -> e.status == 0 || e.status >= 500 || e.status in listOf(401, 408, 429)
                    is TalkError -> e.word in listOf("unsure", "wait")
                    else -> false
                }
                if (!passes || now() >= end) throw e
            }
            delay(2000)
        }
    }

    /** Nothing was said to this request yet. */
    fun isUnanswered(message: Message): Boolean =
        message.isText && message.senderId == me?.id && messages[message.roomId]?.none { it.answer?.to == message.clientId } == true

    /** What happened, for everything that is not something somebody wrote. */
    fun text(message: Message): String {
        fun name(id: String): String {
            val user = user(id)
            // Deleted accounts have no name of their own.
            return if (id == me?.id) "あなた" else if (user.isBot || user.name == "退会した人") user.name else "${user.name}さん"
        }
        // Nobody can tell who did it.
        fun meanwhile(change: Message.Change): String = listOf(change.came to "加わりました", change.went to "いなくなりました").filter { it.first.isNotEmpty() }
            .joinToString("\n") { (who, what) -> "受け取れなかった間に、${who.joinToString("、") { name(it) }}が$what" }
        val who = name(message.senderId)
        message.card?.let { return "${if (it.isPlan) "予定" else "投票"}${if (it.cancelled) "の取り消し" else ""}：${it.title}" }
        return when (message.kind) {
            "" -> message.body
            "photo" -> "写真"
            Sticker.KIND -> message.stickerWords
            "unsent" -> "${who}がメッセージの送信を取り消しました"
            "call" -> message.call?.text(message.senderId == me?.id) ?: "通話"
            "shown" -> {
                val count = maybe { plain.decodeFromString<Map<String, Int>>(message.body)["count"] }
                "${who}が、このトークの会話${count?.let { "${it}件" } ?: ""}を AI に渡しました"
            }
            "title" -> "${who}がグループの名前を「${message.body}」にしました"
            "leave" -> "${who}が退出しました"
            "added" -> "${who}があなたを追加しました" + (message.change?.let { "\n" + meanwhile(it) } ?: "").trimEnd()
            "people" -> {
                val change = message.change ?: return ""
                if (message.senderId.isEmpty()) meanwhile(change)
                else listOf(change.came to "追加しました", change.went to "外しました").filter { it.first.isNotEmpty() }
                    .joinToString("\n") { (whom, what) -> "${who}が${whom.joinToString("、") { name(it) }}を$what" }
            }
            "gap" -> {
                val hole = message.hole
                if (hole == null || hole.waits + hole.lost <= 0) return "この間に、届かなかったメッセージがあります"
                listOfNotNull(
                    if (hole.waits > 0) "この間の${hole.waits}件は、${hole.from.joinToString("、") { name(it) }}が${if (hole.from.all { user(it).isBot }) "動く" else "アプリを開く"}と届きます" else null,
                    if (hole.lost > 0) "${if (hole.waits > 0) "" else "この間の"}${hole.lost}件は戻せません" else null).joinToString("\n")
            }
            else -> "新しいアプリで送られた内容です。アプリを更新すると見られます。"
        }
    }

    private suspend fun change(method: String, path: String) = attempt {
        Api.call<Empty>(method, path, token)
        refresh()
    }

    /** Shows what went wrong on the main screen. A sheet has to show it itself. */
    suspend fun attempt(work: suspend () -> Unit) { try { work() } catch (_: CancellationException) {} catch (e: Exception) { error = e.message } }
}

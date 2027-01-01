package dev.musubi.app

import android.app.Application
import android.app.KeyguardManager
import android.content.Intent
import android.net.Uri
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.BackHandler
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.browser.auth.AuthTabIntent
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveableStateHolder
import androidx.compose.runtime.setValue
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Modifier
import androidx.core.content.getSystemService
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.lifecycle.lifecycleScope
import androidx.lifecycle.repeatOnLifecycle
import kotlin.coroutines.resume
import kotlinx.coroutines.CancellableContinuation
import kotlinx.coroutines.awaitCancellation
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.suspendCancellableCoroutine

class Musubi : Application() {
    override fun onCreate() {
        super.onCreate()
        Place.begin(this)
    }
}

/** What belongs to the app rather than to a window, so that it survives those. */
object App {
    /** Nothing until the key store can be asked. A closed one must not be taken for an empty one. */
    var store: Store? by mutableStateOf(null)
    val nav = Nav()
    val started = android.os.SystemClock.elapsedRealtime()
}

val LocalStore = staticCompositionLocalOf<Store> { error("no store") }
val LocalNav = staticCompositionLocalOf<Nav> { error("no nav") }

/** Something that covers the three tabs. */
sealed interface Screen {
    data class Chat(val room: String) : Screen
    /** Who is there, their names and what can be done about them. */
    data class ChatInfo(val room: String) : Screen
    data object AddFriend : Screen
    data class Stickers(/** What was asked for. */ val order: String) : Screen
    data class ShowInvite(val code: Invite.Code) : Screen
    data object NewGroup : Screen
    data object Account : Screen
    /** With the [key] from a link that opened the app. */
    data class AddDevice(val key: String? = null) : Screen
    data class AddBot(val code: String) : Screen {
        /** Android keeps the names of open pages, and must not keep the bot's secret. */
        override fun toString() = "AddBot(${code.hashCode()})"
    }
}

class Nav {
    enum class Tab { Talk, Plans, Secretary }
    var tab by mutableStateOf(Tab.Talk)
    val stack = mutableStateListOf<Screen>()
    val top: Screen? get() = stack.lastOrNull()
    fun open(screen: Screen) { if (top != screen) stack += screen }
    fun back() { stack.removeLastOrNull() }
    /** Leaves everything else for this chat. */
    fun openChat(room: String) {
        tab = Tab.Talk
        stack.clear()
        stack += Screen.Chat(room)
    }
    fun home() = stack.clear()
}

class MainActivity : ComponentActivity() {
    /** One question at a time. Those about permissions and those about the owner never answer each other. */
    private class Question {
        private var asked: CancellableContinuation<Boolean>? = null
        fun answered(yes: Boolean) { asked?.takeIf { it.isActive }?.resume(yes); asked = null }
        suspend fun ask(show: () -> Unit): Boolean = suspendCancellableCoroutine { answered(false); asked = it; show() }
    }
    private val aboutPermission = Question()
    private val aboutOwner = Question()
    private val permission = registerForActivityResult(ActivityResultContracts.RequestPermission()) { aboutPermission.answered(it) }
    private val owner = registerForActivityResult(ActivityResultContracts.StartActivityForResult()) { aboutOwner.answered(it.resultCode == RESULT_OK) }
    private val memberPage = AuthTabIntent.registerActivityResultLauncher(this) { Member.ended(it.resultUri?.takeIf { _ -> it.resultCode == AuthTabIntent.RESULT_OK }) }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        Reminders.asker = {
            if (android.os.Build.VERSION.SDK_INT >= 33 && ask(android.Manifest.permission.POST_NOTIFICATIONS)) lifecycleScope.launch { Push.register() }
        }
        current = this
        coverLock(Calls.now != null && !Calls.isSmall || Calls.expected != null)
        if (savedInstanceState == null) take(intent)
        setContent { Look { Root() } }
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        take(intent)
    }

    override fun onDestroy() {
        // Nobody else would ever answer.
        aboutPermission.answered(false)
        aboutOwner.answered(false)
        if (current === this) { current = null; Reminders.asker = null }
        super.onDestroy()
    }

    override fun onStart() { super.onStart(); Calls.isVisible = true }
    // Turned or folded, it is there again at once.
    override fun onStop() { super.onStop(); if (!isChangingConfigurations) Calls.isVisible = false }

    /** A call is shown without unlocking the phone, and nothing else is. */
    fun coverLock(yes: Boolean) {
        setShowWhenLocked(yes)
        setTurnScreenOn(yes)
    }

    fun askToUnlock() = getSystemService<KeyguardManager>()!!.requestDismissKeyguard(this, null)

    private fun take(intent: Intent) {
        if (intent.flags and Intent.FLAG_ACTIVITY_LAUNCHED_FROM_HISTORY != 0) return
        if (intent.scheme == "call") return CallService.opened(intent)
        if (intent.scheme == "stickers") { openedStickers = intent.data?.schemeSpecificPart; return }
        // From browsers that do not hand it over themselves.
        if (intent.action == Intent.ACTION_VIEW) intent.data?.let { Member.take(it) }
        // Any app can send one, also with something in it that cannot be read.
        if (intent.scheme == "reminder" || intent.scheme == "message") maybe { intent.getStringExtra("room") }?.let { Reminders.opened = it }
        if (intent.action == Intent.ACTION_VIEW) intent.dataString?.let { link ->
            val invite = Invite.code(link)
            if (invite != null) opened = invite else openedCode = OpenedCode.find(link)
        }
    }

    suspend fun ask(name: String): Boolean = aboutPermission.ask { permission.launch(name) }

    /** Fingerprint, face or the screen lock. A phone without any of them has nothing to ask for. */
    suspend fun confirmOwner(reason: String): Boolean {
        val guard = getSystemService<KeyguardManager>()!!
        if (!guard.isDeviceSecure) return true
        // The newer way needs a fragment, and shows the same.
        @Suppress("DEPRECATION") val intent = guard.createConfirmDeviceCredentialIntent(getString(R.string.app_name), reason) ?: return true
        return aboutOwner.ask { owner.launch(intent) }
    }

    /** One of Tachyon's pages, in the browser that the person uses otherwise. It ends with a link of ours. */
    fun openMemberPage(page: Uri) = AuthTabIntent.Builder().build().launch(memberPage, page, "musubi")

    companion object {
        var current: MainActivity? = null
            private set
        /** The invite that opened the app, until there is a store to take it. */
        var opened: Invite.Code? by mutableStateOf(null)
        /** The order whose notice was tapped. */
        var openedStickers: String? by mutableStateOf(null)
        /** The same for a device or a bot. */
        var openedCode: OpenedCode? by mutableStateOf(null)
    }
}

suspend fun confirmOwner(reason: String): Boolean = MainActivity.current?.confirmOwner(reason) ?: false

@Composable private fun Root() {
    val store = App.store
    val nav = App.nav
    if (store == null) {
        LaunchedEffect(Unit) {
            while (App.store == null) {
                App.store = Store.ifPossible()
                if (App.store == null) delay(1000)
            }
        }
        return Waiting()
    }
    CompositionLocalProvider(LocalStore provides store, LocalNav provides nav) {
        LaunchedEffect(MainActivity.opened) { MainActivity.opened?.let { store.openedInvite = it; MainActivity.opened = null } }
        // Only a device that is in use can add another one, or a bot.
        LaunchedEffect(MainActivity.openedCode) { if (store.token == null || store.waiting) MainActivity.openedCode = null }
        // Whoever comes next begins at the start.
        LaunchedEffect(store.token == null || store.waiting) { if (store.token == null || store.waiting) nav.home() }
        LaunchedEffect(Member.closed) { if (Member.closed > 0 && store.token != null) store.recheckMember() }
        if (store.token == null) SignInScreen() else if (store.waiting) WaitingScreen() else CallCover { Main(store, nav) }
        IntruderWarning()
        ErrorDialog(store.error) { store.error = null }
    }
}

@Composable private fun Main(store: Store, nav: Nav) {
    val life = LocalLifecycleOwner.current.lifecycle
    val state by life.currentStateFlow.collectAsStateWithLifecycle()
    // Nothing is marked read while another app is in front.
    val visible = if (!state.isAtLeast(Lifecycle.State.RESUMED)) null else (nav.top as? Screen.Chat)?.room ?: store.desk?.id?.takeIf { nav.tab == Nav.Tab.Secretary && nav.stack.isEmpty() }
    LaunchedEffect(visible) { store.open(visible) }
    LaunchedEffect(state.isAtLeast(Lifecycle.State.RESUMED)) { store.saveNow() }
    LaunchedEffect(store) { life.repeatOnLifecycle(Lifecycle.State.STARTED) { try { Connection.want("screen", true); awaitCancellation() } finally { Connection.want("screen", false) } } }
    LaunchedEffect(store.openedInvite) {
        store.openedInvite?.let { nav.home(); nav.tab = Nav.Tab.Talk; nav.open(Screen.ShowInvite(it)); store.openedInvite = null }
    }
    LaunchedEffect(MainActivity.openedCode) {
        val screen = when (val code = MainActivity.openedCode) {
            is OpenedCode.Device -> Screen.AddDevice(code.key)
            is OpenedCode.Bot -> Screen.AddBot(code.code)
            null -> return@LaunchedEffect
        }
        nav.home(); nav.tab = Nav.Tab.Talk; nav.open(screen)
        MainActivity.openedCode = null
    }
    LaunchedEffect(MainActivity.openedStickers) { MainActivity.openedStickers?.let { nav.home(); nav.tab = Nav.Tab.Talk; nav.open(Screen.Stickers(it)); MainActivity.openedStickers = null } }
    // Here and not on the page that began it: the app may have been ended meanwhile, and that page closed.
    LaunchedEffect(Member.back) {
        val back = Member.back ?: return@LaunchedEffect
        Member.back = null
        // Any app can send such a link.
        if (Secrets.member?.adding == true) lasting.launch {
            store.attempt { Member.finish(back, adding = true)?.let { store.addLogin(it) } }
        }
    }
    LaunchedEffect(Reminders.opened) {
        val room = Reminders.opened ?: return@LaunchedEffect
        if (room.isEmpty()) { nav.home(); nav.tab = Nav.Tab.Plans } else nav.openChat(room)
        Reminders.opened = null
    }
    BackHandler(nav.stack.isNotEmpty() || nav.tab != Nav.Tab.Talk) { if (nav.stack.isEmpty()) nav.tab = Nav.Tab.Talk else nav.back() }
    if (store.codeToKeep != null) return KeepCodeScreen()
    if (store.oldDevices.isNotEmpty()) return OldDevicesScreen()
    // A page that another one covers comes back as it was. A closed one begins anew, also after the app was ended.
    key(App.started) {
        val pages = rememberSaveableStateHolder()
        val known = remember { HashSet<String>() }
        val open = nav.stack.map { it.toString() }.toSet()
        SideEffect { (known - open).forEach { pages.removeState(it); known -= it }; known += open }
        val top = nav.top
        pages.SaveableStateProvider(top?.toString() ?: "home") { Shown(top, store, nav) }
    }
}

@Composable private fun Shown(top: Screen?, store: Store, nav: Nav) {
    when (top) {
        null -> HomeScreen()
        is Screen.Chat -> {
            val room = store.room(top.room)
            var shown by remember { mutableStateOf(false) }
            if (room != null) { ChatScreen(room); SideEffect { shown = true } }
            else if (shown) Gone(nav)
            else {
                // Just made, it may come into the list a moment later.
                Waiting()
                LaunchedEffect(Unit) { delay(10_000); nav.home() }
            }
        }
        is Screen.ChatInfo -> store.room(top.room)?.let { ChatInfoScreen(it) } ?: Gone(nav)
        Screen.AddFriend -> AddFriendScreen()
        is Screen.ShowInvite -> InviteScreen(top.code)
        is Screen.Stickers -> {
            val maker = store.maker
            val set = maker.set
            if (maker.isTalk(top.order) || set == null && maker.turns.isNotEmpty()) StickerTalkScreen(nav::back)
            else if (set != null) Page("8枚セット", nav::back) { StickerSetPage(set, Modifier.padding(it).fillMaxSize()) { nav.back() } }
            else Gone(nav)
        }
        Screen.NewGroup -> NewGroupScreen()
        Screen.Account -> AccountScreen()
        is Screen.AddDevice -> AddDeviceScreen(top.key)
        is Screen.AddBot -> AddBotScreen(top.code)
    }
}

@Composable private fun Gone(nav: Nav) { LaunchedEffect(Unit) { nav.home() } }

/** So that nobody mistakes whether this phone has anything to ask for. */
fun hasScreenLock(): Boolean = Place.context.getSystemService<KeyguardManager>()!!.isDeviceSecure


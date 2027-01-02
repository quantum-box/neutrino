package dev.musubi.app

import android.Manifest
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.service.notification.StatusBarNotification
import androidx.core.app.NotificationCompat
import androidx.core.app.Person
import androidx.core.content.getSystemService
import androidx.lifecycle.Lifecycle
import com.google.firebase.FirebaseApp
import com.google.firebase.messaging.FirebaseMessaging
import com.google.firebase.messaging.FirebaseMessagingService
import com.google.firebase.messaging.RemoteMessage
import java.util.UUID
import java.util.concurrent.CompletableFuture
import java.util.concurrent.TimeUnit
import java.util.concurrent.TimeoutException
import kotlin.concurrent.thread
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeoutOrNull
import kotlinx.serialization.Serializable

/** Notifications that come from outside, while the app is closed. The server and Google only know
 * that there is something, so this phone opens the message itself and writes the notification. */
object Push {
    private const val CHANNEL = "messages"
    private const val WARNINGS = "account"
    private const val STICKERS = "stickers"
    private const val REPORTS = "reports"
    private const val MESSAGE = "message:"
    private const val WARNING = "warning:"
    /** Where Google reaches this app. */
    private const val ID = "pushId"
    private const val REGISTERED = "pushRegistered"
    const val FIXED = "新しいメッセージ"
    /** So many of one chat are in its notification. */
    private const val MOST = 8

    private val context get() = Place.context
    private val notices get() = context.getSystemService<NotificationManager>()!!
    private val hasGoogle: Boolean get() = FirebaseApp.getApps(context).isNotEmpty()
    /** Builds for development do without Google: see ring.sh. */
    val isPossible: Boolean get() = hasGoogle || BuildConfig.DEBUG

    /** Also false if only these were turned off, in the settings of the system. */
    fun isAllowed(): Boolean = notices.areNotificationsEnabled() && notices.getNotificationChannel(CHANNEL)?.importance != NotificationManager.IMPORTANCE_NONE

    // Where to ring

    /** At every connection, and once the person has allowed notifications. */
    suspend fun register() {
        if (!isPossible) return
        // What nobody sees makes Google slow down what comes later.
        if (!isAllowed()) return unregister()
        // Its answer goes to the service below, and may be another one than the last time.
        if (hasGoogle) maybe { FirebaseMessaging.getInstance().register() }
        else if (Place.settings.getString(ID, null) == null) Place.set(ID, "standin-${UUID.randomUUID()}")
        tell()
    }

    @Serializable private class Registration(val service: String, val token: String, val key: String)
    private suspend fun tell() {
        val id = Place.settings.getString(ID, null) ?: return
        val session = Secrets.session?.takeIf { it.active } ?: return
        val key = maybe { Secrets.noteKey(create = true) } ?: return
        maybe { Api.call<Empty, _>("PUT", "/v1/push", session.token, Registration("google", id, key.joinToString("") { "%02x".format(it) })) } ?: return
        Place.set(REGISTERED, true)
    }

    private suspend fun unregister() {
        val session = Secrets.session
        if (session == null || !Place.isSet(REGISTERED)) return
        maybe { Api.call<Empty>("DELETE", "/v1/push", session.token) } ?: return
        Place.forget(REGISTERED)
    }

    /** Whoever uses this phone next has no business with these. */
    fun forget() {
        for (shown in shown()) notices.cancel(shown.tag, shown.id)
        notices.activeNotifications.filter { it.tag?.startsWith(WARNING) == true }.forEach { notices.cancel(it.tag, it.id) }
        forgetStickers()
        Secrets.forgetNoteKey()
        // The server may not have heard of it.
        if (hasGoogle && Place.settings.getString(ID, null) != null) maybe { FirebaseMessaging.getInstance().unregister() }
        Place.forget(ID)
        Place.forget(REGISTERED)
    }

    /** No onNewToken: that belongs to the tokens from before. */
    @android.annotation.SuppressLint("MissingFirebaseInstanceTokenRefresh")
    class Service : FirebaseMessagingService() {
        override fun onRegistered(installationId: String) {
            Place.set(ID, installationId)
            runBlocking { withTimeoutOrNull(8000) { tell() } }
        }
        override fun onMessageReceived(message: RemoteMessage) = arrived(message.data)
        /** So many came while the phone was off that Google gave up on them. */
        override fun onDeletedMessages() { if (Secrets.session?.active == true) add("", Line(0, came = now()), null) }
    }

    // What came

    /** Not on the main thread. The system gives this ten seconds, so it never takes longer than eight. */
    fun arrived(data: Map<String, String>) {
        val session = try { Secrets.certainSession() } catch (_: KeyError) { return add("", Line(0, came = now()), null) }
        if (session?.active != true) return
        data["warning"]?.let { return warn(it) }
        // On screen it finds out by itself: see StickerMaker and StickerSet.
        data["stickers"]?.let { if (!Calls.isVisible) stickers(it, data["made"] != "0"); return }
        val note = maybe { Secrets.noteKey() }?.let { Note.open(data["m"] ?: "", it) } ?: return add("", Line(0, came = now()), null)
        when (note.kind) {
            Note.Kind.Read -> keepOnly { room, line -> room != note.room || line.n > note.n }
            // They see it in the app.
            Note.Kind.Message -> if (MainActivity.current?.lifecycle?.currentState?.isAtLeast(Lifecycle.State.STARTED) != true) ring(session, note)
        }
    }

    private fun ring(session: Session, note: Note) {
        val fixed = Line(note.n, came = now())
        // Only what it says about a call is of use then.
        val hides = Place.isSet(Reminders.HIDES)
        if (hides) add(note.room, fixed, null)
        val glance = Glance(session)
        val answer = CompletableFuture<Glance.Answer>()
        thread { answer.complete(glance.read(note)) }
        fun wait(ms: Long) = try { answer.get(ms, TimeUnit.MILLISECONDS) } catch (_: TimeoutException) { null }
        // On a slow line the fixed text comes first, and stays if this is ended in the middle.
        var isLate = false
        val said = if (hides) wait(7000) else wait(3000) ?: run {
            isLate = true
            add(note.room, fixed, null)
            // The system lists a notification only a moment after it was given one.
            Thread.sleep(200)
            wait(4800)
        }
        if (said == null) glance.stop()
        // Signed out meanwhile, or somebody else is here now.
        if (Secrets.session?.token != session.token) return forgetRoom(note.room)
        when (said) {
            is Glance.Answer.Words -> if (said.rings) {
                forgetLine(note)
                lasting.launch { Calls.expect(Calls.Expected(note.room, said.who.takeIf { !hides }, said.call?.video == true) { missed(note.room, note.n, said.who, said.body) }) }
            } else if (!hides) add(note.room, fixed.copy(who = said.who, body = said.body, at = said.at), said.group, onlyIfShown = isLate)
            Glance.Answer.Known -> keepOnly { room, line -> room != note.room || line.n != note.n }
            Glance.Answer.Nothing, null -> if (!hides) add(note.room, fixed, null, onlyIfShown = isLate)
        }
    }

    private fun forgetLine(note: Note) = keepOnly { room, line -> room != note.room || line.n != note.n }

    /** It rang here, and nobody answered. */
    fun missed(room: String, n: Long, who: String, body: String) = add(room, Line(n, who, body, now(), now()), null)

    // What is shown: one notification for each chat

    /** Something said at place [n]. Without [who], that is all there is to say. [came]: when it got here. */
    @Serializable data class Line(val n: Long, val who: String? = null, val body: String? = null, val at: Long = 0, val came: Long)
    @Serializable data class Notice(val lines: List<Line>, val group: String? = null) {
        /** The same place again says the same or more. */
        fun with(new: Line, group: String?): Notice {
            val old = lines.firstOrNull { it.n == new.n }
            val best = if (old?.who != null && new.who == null) old else new
            return Notice((lines.filter { it.n != new.n } + best).sortedBy { it.n }.takeLast(MOST), group ?: this.group)
        }
        fun has(n: Long) = lines.any { it.n == n }
        fun withoutWords() = Notice(lines.map { Line(it.n, came = it.came) })
    }

    private fun shown(): List<StatusBarNotification> = notices.activeNotifications.filter { it.tag?.startsWith(MESSAGE) == true }
    private val StatusBarNotification.room get() = tag.removePrefix(MESSAGE)
    private val StatusBarNotification.notice: Notice get() = maybe { plain.decodeFromString<Notice>(notification.extras.getString("notice")!!) } ?: Notice(emptyList())

    /** [onlyIfShown]: its fixed text was there before. If that is gone, they tapped it, swiped it
     * away or read the message elsewhere, and it does not come back. */
    @Synchronized private fun add(room: String, line: Line, group: String?, onlyIfShown: Boolean = false) {
        val old = shown().firstOrNull { it.room == room }?.notice ?: Notice(emptyList())
        if (onlyIfShown && !old.has(line.n)) return
        // Unlocking the words of what has rung already is no reason to ring again.
        // They may have chosen to hide the words while these were being unlocked.
        val new = old.with(line, group).let { if (Place.isSet(Reminders.HIDES)) it.withoutWords() else it }
        if (new != old) show(room, new, isQuiet = line.n != 0L && old.has(line.n))
    }

    @Synchronized private fun keepOnly(isNews: (String, Line) -> Boolean) {
        for (old in shown()) {
            val notice = old.notice
            val rest = notice.lines.filter { isNews(old.room, it) }
            if (rest.isEmpty()) notices.cancel(old.tag, old.id) else if (rest != notice.lines) show(old.room, notice.copy(lines = rest), isQuiet = true)
        }
    }

    private fun forgetRoom(room: String) = notices.cancel(MESSAGE + room, 0)

    /** Takes away what was read, or is about a chat without a place here. A chat that is missing
     * from [places] may have begun after they were asked for, at [asOf]. */
    fun tidy(places: Map<String, Long>, left: Set<String>, asOf: Long) = keepOnly { room, line ->
        places[room]?.let { line.n > it } ?: (room !in left && line.came >= asOf)
    }

    /** After the choice whether names and words may be shown. */
    @Synchronized fun renew() {
        if (!Place.isSet(Reminders.HIDES)) return
        for (old in shown()) show(old.room, old.notice.withoutWords(), isQuiet = true)
    }

    private fun mayShow() = Build.VERSION.SDK_INT < 33 || context.checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) == PackageManager.PERMISSION_GRANTED

    private fun open(what: Uri, room: String?): PendingIntent = PendingIntent.getActivity(context, 0, Intent(context, MainActivity::class.java).setData(what)
        .apply { room?.let { putExtra("room", it) } }.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK), PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)

    private fun show(room: String, notice: Notice, isQuiet: Boolean) {
        if (!mayShow()) return
        notices.createNotificationChannel(NotificationChannel(CHANNEL, "メッセージ", NotificationManager.IMPORTANCE_HIGH))
        val made = NotificationCompat.Builder(context, CHANNEL).setSmallIcon(R.drawable.notice).setAutoCancel(true).setOnlyAlertOnce(isQuiet)
            .setCategory(Notification.CATEGORY_MESSAGE).setPriority(NotificationCompat.PRIORITY_HIGH).setVisibility(NotificationCompat.VISIBILITY_PRIVATE)
            .setWhen(notice.lines.maxOf { it.came }).setShowWhen(true)
            .setContentIntent(open(Uri.fromParts("message", room, null), room.ifEmpty { null }))
        made.extras.putString("notice", plain.encodeToString(notice))
        if (notice.lines.all { it.who == null }) made.setContentTitle(FIXED) else {
            val app = context.getString(R.string.app_name)
            val style = NotificationCompat.MessagingStyle(Person.Builder().setName(app).build()).setConversationTitle(notice.group).setGroupConversation(notice.group != null)
            for (line in notice.lines) style.addMessage(line.body ?: FIXED, if (line.at > 0) line.at else line.came, Person.Builder().setName(line.who ?: app).build())
            made.setStyle(style)
        }
        notices.notify(MESSAGE + room, 0, made.build())
    }

    /** [order]: what was asked for, so that a tap opens the right page. */
    fun stickers(order: String, isMade: Boolean) {
        if (!mayShow()) return
        notices.createNotificationChannel(NotificationChannel(STICKERS, "スタンプ", NotificationManager.IMPORTANCE_DEFAULT))
        notices.notify(STICKERS, 0, NotificationCompat.Builder(context, STICKERS).setSmallIcon(R.drawable.notice).setAutoCancel(true).setOnlyAlertOnce(true)
            .setContentTitle(if (isMade) "スタンプができました" else "スタンプを描けませんでした").setContentText(if (isMade) "押すと見られます。" else "押すと、もう一度試せます。")
            .setContentIntent(open(Uri.fromParts("stickers", order, null), null)).build())
    }
    fun forgetStickers() = notices.cancel(STICKERS, 0)

    /** For those who run the service. Nobody else is ever sent this. */
    private fun report() {
        notices.createNotificationChannel(NotificationChannel(REPORTS, "運営へのお知らせ", NotificationManager.IMPORTANCE_HIGH))
        notices.notify(REPORTS, 0, NotificationCompat.Builder(context, REPORTS).setSmallIcon(R.drawable.notice).setAutoCancel(true).setPriority(NotificationCompat.PRIORITY_HIGH)
            .setContentTitle("通報が届きました").setContentText("運営画面で内容を確かめてください。").setContentIntent(open(Uri.fromParts("report", "", null), null)).build())
    }

    /** The words are this app's own. Only which of them, the server says. */
    private fun warn(name: String) {
        if (!mayShow()) return
        val text = when (name) {
            "restart" -> "アカウントをはじめ直す申し込みがありました。心当たりがなければ、アプリを開いて止めてください。"
            "device" -> "新しい端末がログインを待っています。心当たりがなければ、許可しないでください。"
            "deletion" -> "アカウントの削除が予定されました。心当たりがなければ、アプリを開いて取り消してください。"
            "report" -> return report()
            else -> return
        }
        notices.createNotificationChannel(NotificationChannel(WARNINGS, "アカウントの安全", NotificationManager.IMPORTANCE_HIGH))
        notices.notify(WARNING + name, 0, NotificationCompat.Builder(context, WARNINGS).setSmallIcon(R.drawable.notice).setContentTitle("アカウントの確認")
            .setContentText(text).setStyle(NotificationCompat.BigTextStyle().bigText(text)).setAutoCancel(true).setPriority(NotificationCompat.PRIORITY_HIGH)
            .setContentIntent(open(Uri.fromParts("warning", name, null), null)).build())
    }
}

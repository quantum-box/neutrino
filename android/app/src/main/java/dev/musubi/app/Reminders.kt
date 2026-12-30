package dev.musubi.app

import android.Manifest
import android.app.AlarmManager
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.core.app.NotificationCompat
import androidx.core.content.getSystemService
import java.io.File
import kotlinx.serialization.Serializable

/** This device reminds its owner by itself, because the server cannot read any plan. */
object Reminders {
    private const val MOST = 60
    private const val BEFORE = 3_600_000L
    private const val CHANNEL = "reminders"
    const val HIDES = "notificationsHideText"

    /** [until]: until then it stays on screen once it was shown. [room]: the chat it opens, empty for a task. */
    @Serializable data class Item(val id: String, val title: String, val body: String, val room: String, val at: Long, val until: Long)

    private var latest: List<Item>? = null
    private var given: Pair<List<Plan>, List<UserTask>>? = null
    /** The chat of the reminder that was tapped, empty for a task. */
    var opened: String? by mutableStateOf(null)
    /** Set by the activity: asks the person, and returns once they have answered. */
    var asker: (suspend () -> Unit)? = null

    private val context get() = Place.context
    private val file get() = File(Place.folder, "reminders.json")

    /** Also false if only these were turned off, in the settings of the system. */
    fun isAllowed(): Boolean = notices.areNotificationsEnabled() && notices.getNotificationChannel(CHANNEL)?.importance != NotificationManager.IMPORTANCE_NONE

    /** Asked when the person makes a plan, which is when it makes sense to them. */
    suspend fun ask() { if (!isAllowed()) asker?.invoke() }

    /** The first message is when it makes sense to hear of the answer. Only once. */
    suspend fun askOnce(): Boolean {
        if (isAllowed() || Place.isSet("askedToRemind")) return false
        Place.set("askedToRemind", true)
        ask()
        return true
    }

    /** Replaces all reminders with those for these. */
    fun set(plans: List<Plan>, tasks: List<UserTask>) {
        given = plans to tasks
        val hidden = Place.isSet(HIDES)
        set(plans.map { p ->
            Item("plan:${p.id}", if (hidden) "予定が近づいています" else p.card.title, "${p.date.clock} からの予定です。変更がないか、アプリで確認してください。", p.room, p.date - BEFORE, p.date)
        } + tasks.mapNotNull { t ->
            t.dueAt?.let { Item("task:${t.id}", if (hidden) "用事の時刻です" else t.title, if (hidden) "アプリを開いて確かめてください。" else "秘書に頼んだ用事の時刻です。", "", it, Long.MAX_VALUE) }
        })
    }

    /** After the choice whether titles may be shown. */
    fun renew() { given?.let { set(it.first, it.second) } }

    private fun set(items: List<Item>) {
        // For anything sooner the time to remind has passed.
        val wanted = items.filter { it.at > now() }.sortedBy { it.at }.take(MOST)
        if (items == latest) return
        latest = items
        val old = kept()
        // Those whose time has come stay, as long as they are still true. The words may change, but
        // not a title that was shown and should be hidden now.
        val hidden = Place.isSet(HIDES)
        val now = now()
        val current = items.filter { it.until > now }.associateBy { it.id }
        val due = old.filter { it.at <= now }.mapNotNull { was ->
            current[was.id]?.takeIf { it.at == was.at && it.until == was.until && !(hidden && it.title != was.title) }
        }
        val stay = (wanted + due).map { it.id }.toSet()
        for (item in old) if (item.id !in stay) alarms.cancel(ring(item.id))
        for (item in old) if (item.at <= now && due.none { it.id == item.id }) notices.cancel(item.id, 0)
        maybe { file.replace(plain.encodeToString(wanted + due).toByteArray()) }
        // The system may have dropped the alarm of one that did not ring yet.
        val done = rung
        due.filter { mark(it) !in done }.forEach { arrange(it) }
        wanted.forEach { arrange(it) }
        rung = rung intersect kept().map { mark(it) }.toSet()
    }

    /** Those that were shown, so that they do not come again when the phone restarts. */
    private var rung: Set<String>
        get() = Place.settings.getStringSet("rung", null)?.toSet() ?: emptySet()
        set(new) { Place.settings.edit().putStringSet("rung", new).commit() }
    private fun mark(item: Item) = "${item.at} ${item.id}"

    private val alarms get() = context.getSystemService<AlarmManager>()!!
    private val notices get() = context.getSystemService<NotificationManager>()!!
    private fun kept(): List<Item> = maybe { plain.decodeFromString<List<Item>>(android.util.AtomicFile(file).readFully().decodeToString()) } ?: emptyList()

    private fun ring(id: String): PendingIntent = PendingIntent.getBroadcast(context, 0,
        Intent(context, Bell::class.java).setData(Uri.fromParts("reminder", id, null)), PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)

    private fun arrange(item: Item) =
        if (Build.VERSION.SDK_INT < 31 || alarms.canScheduleExactAlarms()) alarms.setExactAndAllowWhileIdle(AlarmManager.RTC_WAKEUP, item.at, ring(item.id))
        else alarms.setWindow(AlarmManager.RTC_WAKEUP, item.at, 10 * 60_000, ring(item.id))

    private fun show(item: Item) {
        if (Build.VERSION.SDK_INT >= 33 && context.checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED) return
        notices.createNotificationChannel(NotificationChannel(CHANNEL, "予定と用事", NotificationManager.IMPORTANCE_HIGH))
        val open = PendingIntent.getActivity(context, 0, Intent(context, MainActivity::class.java).setData(Uri.fromParts("reminder", item.id, null)).putExtra("room", item.room)
            .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK), PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
        notices.notify(item.id, 0, NotificationCompat.Builder(context, CHANNEL).setSmallIcon(R.drawable.notice).setContentTitle(item.title).setContentText(item.body)
            .setStyle(NotificationCompat.BigTextStyle().bigText(item.body)).setContentIntent(open).setAutoCancel(true)
            .setVisibility(NotificationCompat.VISIBILITY_PRIVATE).setPriority(NotificationCompat.PRIORITY_HIGH).build())
    }

    class Bell : BroadcastReceiver() {
        override fun onReceive(context: Context, intent: Intent) {
            val id = intent.data?.schemeSpecificPart ?: return
            kept().firstOrNull { it.id == id && it.until > now() }?.let { show(it); rung = rung + mark(it) }
        }
    }

    /** The system forgets them when the phone restarts. */
    class Restart : BroadcastReceiver() {
        override fun onReceive(context: Context, intent: Intent) {
            if (intent.action != Intent.ACTION_BOOT_COMPLETED && intent.action != Intent.ACTION_MY_PACKAGE_REPLACED) return
            val done = rung
            // Also those whose time came while the phone was off.
            kept().filter { it.until > now() && mark(it) !in done }.forEach { arrange(it) }
        }
    }
}

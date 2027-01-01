package dev.musubi.app

import android.Manifest
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Intent
import android.content.pm.ServiceInfo
import android.net.Uri
import android.os.IBinder
import android.os.PowerManager
import androidx.core.app.NotificationCompat
import androidx.core.app.Person
import androidx.core.app.ServiceCompat
import androidx.core.content.getSystemService
import java.util.UUID
import kotlinx.coroutines.launch

/** Keeps a call going while another app is in front or the phone is locked, with its notification. */
class CallService : Service() {
    private var awake: PowerManager.WakeLock? = null

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        running = this
        // The system insists on it, even if the call is over by now.
        val (notice, kind) = notification() to kind()
        shownKind = kind
        // The microphone is only granted to an app that is on screen at that moment.
        maybe { ServiceCompat.startForeground(this, ID, notice, kind) } ?: maybe { ServiceCompat.startForeground(this, ID, notice, ServiceInfo.FOREGROUND_SERVICE_TYPE_PHONE_CALL) }
        if (awake == null) awake = getSystemService<PowerManager>()!!.newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "musubi:call").also { @Suppress("WakelockTimeout") it.acquire() }
        when (intent?.action) { HANG -> Calls.hang() }
        if (!isNeeded) finish()
        return START_NOT_STICKY
    }

    private fun finish() {
        running = null
        shownKind = 0
        ServiceCompat.stopForeground(this, ServiceCompat.STOP_FOREGROUND_REMOVE)
        stopSelf()
    }

    /** Swiped away from the list of recent apps. */
    override fun onTaskRemoved(rootIntent: Intent?) { if (Calls.now?.phase != Calls.Phase.Ringing) Calls.hang() }

    override fun onDestroy() {
        if (running === this) { running = null; shownKind = 0 }
        awake?.release()
        super.onDestroy()
    }

    companion object {
        private const val ID = 7
        private const val HANG = "hang"
        private const val RINGS = "calls"
        private const val QUIET = "call"
        private var running: CallService? = null
        private var shownKind = 0
        /** Any app can open this one. Only the notification may answer a call with that. */
        private val secret = UUID.randomUUID().toString()

        private val context get() = Place.context
        private val notices get() = context.getSystemService<NotificationManager>()!!
        private val isNeeded get() = Calls.now != null || Calls.expected != null

        private fun kind(): Int {
            val phase = Calls.now?.phase
            val talks = phase != null && phase != Calls.Phase.Ringing && Calls.has(Manifest.permission.RECORD_AUDIO)
            return ServiceInfo.FOREGROUND_SERVICE_TYPE_PHONE_CALL or if (talks && android.os.Build.VERSION.SDK_INT >= 30) ServiceInfo.FOREGROUND_SERVICE_TYPE_MICROPHONE else 0
        }

        /** After every change. */
        fun show() {
            if (!isNeeded) { running?.finish(); notices.cancel(ID); return }
            if (running == null || kind() != shownKind) {
                // Not allowed in the background, unless Google has just passed on a call.
                val started = maybe { context.startForegroundService(Intent(context, CallService::class.java)) }
                if (started != null) return
            }
            maybe { notices.notify(ID, notification()) }
        }

        fun opened(intent: Intent) {
            if (maybe { intent.getStringExtra("secret") } == secret) lasting.launch { Calls.accept() }
        }

        private fun notification(): Notification {
            for ((id, name, weight) in listOf(Triple(RINGS, "着信", NotificationManager.IMPORTANCE_HIGH), Triple(QUIET, "通話中", NotificationManager.IMPORTANCE_LOW)))
                // The app plays the ringtone itself, so that it stops at once.
                notices.createNotificationChannel(NotificationChannel(id, name, weight).apply { setSound(null, null) })
            val now = Calls.now
            val expected = Calls.expected
            val hides = Place.isSet(Reminders.HIDES)
            val name = if (hides) null else now?.let { shown -> App.store?.room(shown.room)?.name(App.store?.me?.id ?: "") } ?: expected?.name
            val isVideo = now?.video ?: expected?.video ?: false
            val rings = now == null && expected != null || now?.phase == Calls.Phase.Ringing
            val open = PendingIntent.getActivity(context, 0, Intent(context, MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK), PendingIntent.FLAG_IMMUTABLE)
            val hang = PendingIntent.getService(context, 0, Intent(context, CallService::class.java).setAction(HANG), PendingIntent.FLAG_IMMUTABLE)
            val answer = PendingIntent.getActivity(context, 0, Intent(context, MainActivity::class.java).setData(Uri.fromParts("call", "answer", null))
                .putExtra("secret", secret).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK), PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
            val who = Person.Builder().setName(name ?: context.getString(R.string.app_name)).setImportant(true).build()
            val style = if (rings) NotificationCompat.CallStyle.forIncomingCall(who, hang, answer) else NotificationCompat.CallStyle.forOngoingCall(who, hang)
            val made = NotificationCompat.Builder(context, if (rings && !Calls.isVisible) RINGS else QUIET).setSmallIcon(R.drawable.notice).setStyle(style.setIsVideo(isVideo))
                .setContentTitle(name ?: context.getString(R.string.app_name)).setContentText((if (isVideo) "ビデオ通話" else "音声通話") + if (rings) "の着信" else "")
                .setCategory(Notification.CATEGORY_CALL).setPriority(if (rings) NotificationCompat.PRIORITY_MAX else NotificationCompat.PRIORITY_LOW)
                .setVisibility(NotificationCompat.VISIBILITY_PRIVATE).setOngoing(true).setOnlyAlertOnce(true).setContentIntent(open)
            // A call notification has to come with one of these or a service.
            if (rings) made.setFullScreenIntent(open, true)
            if (now?.phase == Calls.Phase.Talking) made.setUsesChronometer(true).setShowWhen(true).setWhen(now() - now.secs * 1000)
            return made.build()
        }
    }
}

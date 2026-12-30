package dev.musubi.app

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import kotlin.concurrent.thread

/** Development only: takes from adb what would come from Google. */
class PushTrial : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        val data = listOf("m", "warning").mapNotNull { name -> intent.getStringExtra(name)?.let { name to it } }.toMap()
        val done = goAsync()
        thread { try { Push.arrived(data) } finally { done.finish() } }
    }
}

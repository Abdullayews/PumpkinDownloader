package com.pumpkin.app.service

import android.app.AlarmManager
import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import com.pumpkin.app.core.DownloadManager

/**
 * Starts queued items at a scheduled time. One alarm covers the whole queue:
 * when it fires, every non-completed item becomes eligible (subject to
 * network rules), which also keeps the process from needing per-item alarms.
 */
class ScheduleReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        // Trigger queue pickup; the manager applies Wi-Fi-only / network rules.
        DownloadManager.resumeAll()
    }

    companion object {
        private const val EXTRA_AT = "at"

        /** Schedule a queue pickup at epoch millis (no-op when `at` <= now). */
        fun schedule(context: Context, at: Long) {
            if (at <= System.currentTimeMillis()) return
            val am = context.getSystemService(Context.ALARM_SERVICE) as AlarmManager
            val pi = pending(context, at)
            am.setExactAndAllowWhileIdle(AlarmManager.RTC_WAKEUP, at, pi)
        }

        /** Cancel the alarm previously booked with [schedule]. */
        fun cancel(context: Context, at: Long) {
            val am = context.getSystemService(Context.ALARM_SERVICE) as AlarmManager
            am.cancel(pending(context, at))
        }

        private fun pending(context: Context, at: Long): PendingIntent {
            val intent = Intent(context, ScheduleReceiver::class.java).putExtra(EXTRA_AT, at)
            return PendingIntent.getBroadcast(
                context,
                (at / 60_000L).toInt(), // minute-granularity request code
                intent,
                PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
            )
        }
    }
}

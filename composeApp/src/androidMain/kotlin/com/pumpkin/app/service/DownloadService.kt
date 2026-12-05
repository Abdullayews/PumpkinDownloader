package com.pumpkin.app.service

import android.app.Notification
import android.app.PendingIntent
import android.app.Service
import android.content.Intent
import android.content.pm.ServiceInfo
import android.os.IBinder
import androidx.core.app.NotificationCompat
import androidx.core.app.ServiceCompat
import com.pumpkin.app.R
import com.pumpkin.app.core.DownloadManager
import com.pumpkin.app.util.fmtSpeed
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

/**
 * Foreground service keeping the process (and the Rust engine) alive while
 * downloads run; shows combined progress and Pause/Resume-all actions.
 */
class DownloadService : Service() {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main)
    private var job: Job? = null

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        Notifs.ensureChannels(this)
        when (intent?.action) {
            ACTION_PAUSE_ALL -> DownloadManager.pauseAll()
            ACTION_RESUME_ALL -> DownloadManager.resumeAll()
        }
        goForeground(build())
        if (job == null) {
            job = scope.launch {
                // Watch for idle (nothing running/queued) and re-render at a
                // steady 1 Hz so the progress bar keeps moving even when no
                // event arrives.
                launch {
                    DownloadManager.items.collect {
                        val live = it.any { row -> row.state == "running" || row.state == "queued" }
                        if (!live) { stopForeground(STOP_FOREGROUND_REMOVE); stopSelf() }
                    }
                }
                while (true) {
                    goForeground(build())
                    delay(1000)
                }
            }
        }
        return START_STICKY
    }

    private fun goForeground(n: Notification) {
        runCatching {
            if (android.os.Build.VERSION.SDK_INT >= 29) {
                ServiceCompat.startForeground(this, 1, n, ServiceInfo.FOREGROUND_SERVICE_TYPE_DATA_SYNC)
            } else {
                startForeground(1, n)
            }
        }
    }

    private fun build(): Notification {
        val rows = DownloadManager.items.value
        val active = rows.filter { it.state == "running" }
        val queued = rows.count { it.state == "queued" }
        val speed = active.sumOf { DownloadManager.speeds.value[it.id]?.first ?: 0L }
        val paused = rows.any { it.state == "paused" }
        // Most-progressed file gets named in the body so the notification
        // stays informative when several downloads run at once.
        val headline = active.maxByOrNull { it.bytesDone }
        val b = NotificationCompat.Builder(this, Notifs.CH_PROGRESS)
            .setSmallIcon(R.drawable.ic_notif).setOngoing(true).setOnlyAlertOnce(true)
            .setContentIntent(Notifs.openApp(this))
            .setContentTitle(if (active.isEmpty()) "Pumpkin - waiting" else "Pumpkin - ${active.size} active")
            .setContentText(
                listOfNotNull(
                    headline?.outPath?.substringAfterLast('/')?.takeIf { it.isNotEmpty() },
                    fmtSpeed(speed).ifBlank { null },
                    if (queued > 0) "$queued queued" else null,
                )
                    .joinToString(" - ")
            )
        val known = active.filter { it.total != null && it.total!! > 0 }
        if (known.isNotEmpty()) {
            val tot = known.sumOf { it.total!! }; val dl = known.sumOf { it.bytesDone }
            b.setProgress(1000, ((dl.toDouble() / tot) * 1000).toInt(), false)
        } else if (active.isNotEmpty()) {
            b.setProgress(0, 0, true)
        }
        fun act(a: String, label: String) = PendingIntent.getService(
            this, a.hashCode(), Intent(this, DownloadService::class.java).setAction(a),
            PendingIntent.FLAG_IMMUTABLE,
        ).let { NotificationCompat.Action(0, label, it) }
        b.addAction(act(ACTION_PAUSE_ALL, "Pause all"))
        if (paused) b.addAction(act(ACTION_RESUME_ALL, "Resume all"))
        return b.build()
    }

    override fun onDestroy() { scope.cancel(); job = null; super.onDestroy() }

    companion object {
        const val ACTION_PAUSE_ALL = "com.pumpkin.PAUSE_ALL"
        const val ACTION_RESUME_ALL = "com.pumpkin.RESUME_ALL"
    }
}

package com.pumpkin.app.core

import android.app.Application
import android.content.Context
import android.content.Intent
import android.net.ConnectivityManager
import android.net.Network
import android.net.NetworkCapabilities
import androidx.core.content.ContextCompat
import com.pumpkin.app.service.DownloadService
import com.pumpkin.app.service.Notifs
import com.pumpkin.core.CoreEvent
import com.pumpkin.core.DownloadRow
import com.pumpkin.core.PumpkinCore
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch

/**
 * App-level download manager on top of the shared [PumpkinCore]:
 * owns the core lifecycle, exposes a reactive queue, routes engine events,
 * applies settings (network config), keeps the foreground service alive
 * while work runs and re-checks network rules (Wi-Fi-only).
 */
object DownloadManager {
    lateinit var app: Application; private set
    lateinit var settings: Settings; private set
    val core = PumpkinCore()

    private val _items = MutableStateFlow<List<DownloadRow>>(emptyList())
    val items: StateFlow<List<DownloadRow>> = _items

    /** Live speeds and ETAs keyed by item id. */
    private val _speeds = MutableStateFlow<Map<String, Pair<Long, Long>>>(emptyMap())
    val speeds: StateFlow<Map<String, Pair<Long, Long>>> = _speeds

    /** Bumps whenever theme settings change so the UI recomposes. */
    private val _themeTick = MutableStateFlow(0)
    val themeTick: StateFlow<Int> = _themeTick

    /** Finished-download history, newest first (reactive). */
    private val _history = MutableStateFlow<List<com.pumpkin.core.HistoryRow>>(emptyList())
    val history: StateFlow<List<com.pumpkin.core.HistoryRow>> = _history

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)

    fun init(a: Application) {
        app = a
        settings = Settings(a)
        val dir = a.filesDir
        core.init(
            dbPath = dir.resolve("queue.sqlite3").absolutePath,
            downloadDir = getExternalFilesDir(a).absolutePath,
        )
        applyNetworkConfig()
        applyConcurrency()
        _items.value = core.list()
        _history.value = core.history()
        core.setEventListener { json -> handleEvent(json) }
        registerNetworkCallback()
        scope.launch {
            while (isActive) {
                runCatching { refresh() }
                delay(if (_items.value.any { it.state == "running" }) 1000 else 3000)
            }
        }
    }

    /** Where downloads land (app-scoped external dir; no permission needed). */
    fun downloadDir(): java.io.File = getExternalFilesDir(app)

    private fun getExternalFilesDir(a: Context): java.io.File =
        a.getExternalFilesDir(null)?.let { java.io.File(it, "downloads") } ?: java.io.File(a.filesDir, "downloads")

    // -------------------------------------------------------------- config

    /** Push proxy / User-Agent / TLS settings into the Rust core. */
    fun applyNetworkConfig() {
        core.setConfig(settings.userAgent, settings.proxy, settings.verifySsl)
    }

    /** Push the max-live-downloads cap into the Rust engine (1..=8). */
    fun applyConcurrency() {
        core.setConcurrency(settings.maxConcurrent)
    }

    /** Signal the theme changed (accent / mode / dynamic) without a restart. */
    fun notifyThemeChanged() {
        _themeTick.update { it + 1 }
    }

    // -------------------------------------------------------------- commands

    fun add(url: String, parts: Int): String? {
        val id = core.add(url, null, parts)
        if (id.isNotEmpty()) startIfAllowed(id)
        return id.ifEmpty { null }
    }

    /** Extended add with mirrors, headers, hashes and a cookie-jar path. */
    fun addAdvanced(
        url: String,
        parts: Int,
        mirrors: String,
        headers: String,
        md5: String,
        sha256: String,
        cookieJar: String,
    ): String? {
        val id = core.add(url, null, parts, mirrors, headers, md5, sha256, cookieJar)
        if (id.isNotEmpty()) startIfAllowed(id)
        return id.ifEmpty { null }
    }

    /** Write the full backup document to a file; returns bytes written. */
    fun exportBackupTo(path: String): Int {
        val json = core.exportBackup()
        return runCatching {
            java.io.File(path).writeText(json)
            json.length
        }.getOrDefault(0)
    }

    /** Restore from a backup file; returns the number of rows restored. */
    fun importBackupFrom(path: String): Int =
        runCatching {
            val json = java.io.File(path).readText()
            val n = core.importBackup(json)
            refresh()
            n
        }.getOrDefault(0)

    fun startIfAllowed(id: String) {
        if (!networkAllowed()) return
        core.start(id)
        refresh()
        ensureService()
    }

    fun pause(id: String) { core.pause(id); refresh() }
    fun resume(id: String) { startIfAllowed(id) }
    fun pauseAll() { core.pauseAll(); refresh() }
    fun resumeAll() { if (networkAllowed()) { core.resumeAll() }; refresh() }

    fun removeAll(vararg states: String) {
        core.removeAll(states.joinToString(","))
        _speeds.value = emptyMap()
        refresh()
    }

    fun remove(id: String, deleteFile: Boolean) {
        core.remove(id, deleteFile && !settings.keepPartialOnRemove)
        _speeds.update { it - id }
        refresh()
    }

    fun hasActive(): Boolean = _items.value.any { it.state == "running" || it.state == "queued" }

    fun refresh() {
        _items.value = core.list()
        _history.value = core.history()
        if (!hasActive()) stopService()
    }

    /** Delete every history row and refresh. */
    fun clearHistory() {
        core.clearHistory()
        _history.value = emptyList()
    }

    // -------------------------------------------------------------- events

    private fun handleEvent(json: String) {
        when (val ev = com.pumpkin.core.EventParser.parse(json)) {
            is CoreEvent.Progress -> _speeds.update { it }
            is CoreEvent.Speed -> _speeds.update { m -> m + (ev.id to (ev.currentBps to ev.averageBps)) }
            is CoreEvent.Completed, is CoreEvent.Failed, is CoreEvent.StateChanged -> refresh()
            null -> Unit
        }
    }

    // -------------------------------------------------------------- platform

    private fun networkAllowed(): Boolean {
        val cm = app.getSystemService(Context.CONNECTIVITY_SERVICE) as ConnectivityManager
        val caps = cm.getNetworkCapabilities(cm.activeNetwork) ?: return false
        if (!caps.hasCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET)) return false
        return !settings.wifiOnly || caps.hasCapability(NetworkCapabilities.NET_CAPABILITY_NOT_METERED)
    }

    private fun registerNetworkCallback() {
        val cm = app.getSystemService(Context.CONNECTIVITY_SERVICE) as ConnectivityManager
        cm.registerDefaultNetworkCallback(object : ConnectivityManager.NetworkCallback() {
            override fun onAvailable(network: Network) {
                // Network came back: auto-resume paused/queued items if allowed.
                if (settings.autoRetry) {
                    _items.value.filter { it.state == "paused" }.forEach { startIfAllowed(it.id) }
                }
            }
        })
    }

    private fun ensureService() {
        runCatching {
            ContextCompat.startForegroundService(app, Intent(app, DownloadService::class.java))
        }
    }

    private fun stopService() {
        runCatching { app.stopService(Intent(app, DownloadService::class.java)) }
    }

    /** Completion notification entry point. */
    fun notifyDone(row: DownloadRow) {
        if (settings.notifyDone) Notifs.done(app, row)
    }
}

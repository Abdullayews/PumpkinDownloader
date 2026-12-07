package com.pumpkin.core

/**
 * One queue row as seen by the UI.
 */
data class DownloadRow(
    val id: String,
    val state: String,
    val bytesDone: Long,
    val total: Long?,
    val outPath: String,
    val createdAt: Long = 0,
    val failReason: String = "",
    val url: String = "",
)

/**
 * A finished download as kept in the history table.
 */
data class HistoryRow(
    val url: String,
    val filename: String,
    val bytes: Long,
    val state: String,
    val finishedAt: Long,
)

/**
 * Events emitted by the core, mapped from the JSON event stream.
 */
sealed interface CoreEvent {
    data class Progress(val id: String, val bytes: Long, val total: Long?, val speedBps: Long) : CoreEvent
    data class Speed(val id: String, val currentBps: Long, val averageBps: Long) : CoreEvent
    data class StateChanged(val id: String, val state: String) : CoreEvent
    data class Completed(val id: String, val bytes: Long) : CoreEvent
    data class Failed(val id: String, val reason: String) : CoreEvent
}

/**
 * The platform-agnostic contract of the download core.
 */
expect class PumpkinCore() {
    /** Initialize with a database path and download directory. */
    fun init(dbPath: String, downloadDir: String)

    /** Enqueue an HTTP download with extended options; returns the item id ("" on failure). */
    fun add(
        url: String,
        filename: String?,
        parts: Int,
        mirrors: String = "[]",
        headers: String = "[]",
        md5: String = "",
        sha256: String = "",
        cookieJar: String = "",
    ): String

    /** Start/pause/resume/remove a queued item. */
    fun start(id: String): Boolean
    fun pause(id: String): Boolean
    fun resume(id: String): Boolean
    fun remove(id: String, deleteFile: Boolean): Boolean

    /** Queue snapshot. */
    fun list(): List<DownloadRow>

    /** Extract the first URL from arbitrary text ("" if none). */
    fun extractUrl(text: String): String

    /** Probe a URL: size, resumability and suggested filename (JSON). */
    fun probe(url: String): String

    /** Apply the global network configuration (User-Agent / proxy / TLS verification). */
    fun setConfig(userAgent: String, proxy: String, verifySsl: Boolean)

    /** Pause / resume every item at once. */
    fun pauseAll()
    fun resumeAll()

    /** Remove every item in the given states ("" = all). */
    fun removeAll(states: String)

    /** Cap live downloads (1..=8); extra starts park as queued. */
    fun setConcurrency(n: Int)

    /** Full backup (queue + history) as one JSON document. */
    fun exportBackup(): String

    /** Restore a backup document; returns the number of restored rows. */
    fun importBackup(json: String): Int

    /** Finished-download history, newest first. */
    fun history(): List<HistoryRow>

    /** Delete every history row. */
    fun clearHistory()

    /** Subscribe to the JSON event stream. */
    fun setEventListener(listener: (String) -> Unit)
}

/**
 * Parse a raw JSON event (as emitted by the Rust core) into a typed event.
 */
object EventParser {
    fun parse(json: String): CoreEvent? {
        // Minimal JSON field extractor: "kind":"Progress" etc.
        val kind = strField(json, "kind") ?: return null
        val id = strField(json, "id") ?: return null
        return when (kind) {
            "Progress" -> CoreEvent.Progress(id, longField(json, "bytes"), optLongField(json, "total"), longField(json, "speed_bps"))
            "Speed" -> CoreEvent.Speed(id, longField(json, "current_bps"), longField(json, "average_bps"))
            "Paused" -> CoreEvent.StateChanged(id, "paused")
            "Retrying" -> CoreEvent.StateChanged(id, "retrying")
            "Completed" -> CoreEvent.Completed(id, longField(json, "bytes"))
            "Failed" -> CoreEvent.Failed(id, strField(json, "reason") ?: "unknown")
            "Cancelled" -> CoreEvent.StateChanged(id, "cancelled")
            "Started" -> CoreEvent.StateChanged(id, "running")
            else -> null
        }
    }

    private fun strField(json: String, key: String): String? {
        val needle = "\"$key\""
        var i = json.indexOf(needle)
        if (i < 0) return null
        i = json.indexOf(':', i + needle.length)
        if (i < 0) return null
        i++
        while (i < json.length && json[i] == ' ') i++
        if (i >= json.length) return null
        if (json[i] == '"') {
            val end = json.indexOf('"', i + 1)
            if (end < 0) return null
            return json.substring(i + 1, end)
        }
        return null
    }

    private fun longField(json: String, key: String): Long {
        val s = rawField(json, key) ?: return 0
        return s.toLongOrNull() ?: 0
    }

    private fun optLongField(json: String, key: String): Long? {
        val s = rawField(json, key) ?: return null
        if (s == "null") return null
        return s.toLongOrNull()
    }

    private fun rawField(json: String, key: String): String? {
        val needle = "\"$key\""
        var i = json.indexOf(needle)
        if (i < 0) return null
        i = json.indexOf(':', i + needle.length)
        if (i < 0) return null
        i++
        while (i < json.length && json[i] == ' ') i++
        if (i >= json.length) return null
        if (json[i] == '"') {
            val end = json.indexOf('"', i + 1)
            if (end < 0) return null
            return json.substring(i + 1, end)
        }
        var end = i
        while (end < json.length && json[end] != ',' && json[end] != '}') end++
        return json.substring(i, end).trim()
    }
}

/**
 * Human-readable byte formatting shared by all platforms.
 */
fun formatBytes(bytes: Long): String {
    if (bytes < 1024) return "$bytes B"
    if (bytes < 1024 * 1024) return "%.1f KB".format(bytes / 1024.0)
    if (bytes < 1024L * 1024 * 1024) return "%.1f MB".format(bytes / 1048576.0)
    return "%.2f GB".format(bytes / 1073741824.0)
}

/**
 * Human-readable speed (bytes/second).
 */
fun formatSpeed(bps: Long): String = formatBytes(bps) + "/s"

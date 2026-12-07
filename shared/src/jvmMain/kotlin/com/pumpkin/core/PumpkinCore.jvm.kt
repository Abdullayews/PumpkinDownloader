package com.pumpkin.core

import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import java.io.File

/**
 * JVM (desktop) actual: the Rust core is not wired on desktop yet 
 * operations fail gracefully so the shared UI can still be previewed.
 */
actual class PumpkinCore actual constructor() {
    private var listener: ((String) -> Unit)? = null

    actual fun init(dbPath: String, downloadDir: String) {
        File(dbPath).parentFile?.mkdirs()
        File(downloadDir).mkdirs()
    }

    actual fun add(
        url: String,
        filename: String?,
        parts: Int,
        mirrors: String,
        headers: String,
        md5: String,
        sha256: String,
        cookieJar: String,
    ): String {
        // Desktop bridge pending; report failure via empty id.
        return ""
    }

    actual fun start(id: String): Boolean = false
    actual fun pause(id: String): Boolean = false
    actual fun resume(id: String): Boolean = false
    actual fun remove(id: String, deleteFile: Boolean): Boolean = false

    private val rows = mutableListOf<DownloadRow>()

    actual fun list(): List<DownloadRow> = rows.toList()

    actual fun setConfig(userAgent: String, proxy: String, verifySsl: Boolean) = Unit
    actual fun pauseAll() = Unit
    actual fun resumeAll() = Unit
    actual fun removeAll(states: String) = Unit
    actual fun setConcurrency(n: Int) = Unit
    actual fun exportBackup(): String = ""
    actual fun importBackup(json: String): Int = 0

    actual fun history(): List<HistoryRow> = emptyList()

    actual fun clearHistory() = Unit

    actual fun extractUrl(text: String): String {
        // Same recognition rules as the Rust implementation.
        val t = text.trim()
        val prefix = when {
            t.startsWith("http://") || t.startsWith("https://") -> t
            t.startsWith("www.") -> "https://$t"
            else -> {
                val i = t.indexOf("http://")
                val j = t.indexOf("https://")
                val at = when {
                    i >= 0 && j >= 0 -> minOf(i, j)
                    i >= 0 -> i
                    j >= 0 -> j
                    else -> -1
                }
                if (at < 0) return ""
                t.substring(at).takeWhile { !it.isWhitespace() }
            }
        }
        return if (prefix.length > 8 && prefix.contains('.')) prefix else ""
    }

    actual fun probe(url: String): String = """{"error":"desktop probe pending"}"""

    actual fun setEventListener(listener: (String) -> Unit) {
        this.listener = listener
    }
}

package com.pumpkin.app.util

import java.net.URI
import java.util.Locale

/**
 * Link helpers: URL extraction, media-site classification and the small
 * ad-block host list used by the built-in browser.
 */
object Links {
    private val urlRe = Regex("""https?://[^\s"'<>]+""", RegexOption.IGNORE_CASE)

    /** Hosts whose media is better fetched through a dedicated extractor. */
    private val ytHosts = listOf(
        "youtube.com", "youtu.be", "youtube-nocookie.com", "vimeo.com", "dailymotion.com", "twitch.tv",
        "twitter.com", "x.com", "instagram.com", "facebook.com", "fb.watch", "tiktok.com", "reddit.com",
        "soundcloud.com", "bilibili.com", "bandcamp.com", "pinterest.com", "streamable.com", "ok.ru",
        "vk.com", "rumble.com", "odysee.com", "mixcloud.com", "9gag.com",
    )

    fun extract(text: String): List<String> {
        val web = urlRe.findAll(text).map { it.value.trimEnd('.', ',', ')', ';') }.toList()
        val magnets = Regex("""magnet:\?xt=[^\s"'<>]+""", RegexOption.IGNORE_CASE)
            .findAll(text).map { it.value }.toList()
        return (web + magnets).distinct()
    }

    /** magnet:, .torrent file path, or .m3u8 playlist - routed by the Rust core. */
    fun isDirectSource(u: String): Boolean =
        u.startsWith("magnet:", true) || u.endsWith(".torrent", true) || u.contains(".m3u8", true)

    fun host(url: String): String =
        runCatching { URI(url).host?.removePrefix("www.")?.lowercase() ?: "" }.getOrDefault("")

    fun isYtHost(url: String): Boolean {
        val h = host(url)
        return ytHosts.any { h == it || h.endsWith(".$it") }
    }

    fun isMediaUrl(url: String): Boolean {
        val path = runCatching { URI(url).path?.lowercase() ?: "" }.getOrDefault("")
        return listOf(".m3u8", ".mpd", ".mp4", ".webm", ".mkv", ".mp3", ".m4a", ".flac", ".ogg", ".flv", ".mov", ".avi")
            .any { path.endsWith(it) }
    }

    private val adHosts = listOf(
        "doubleclick.net", "googlesyndication.com", "googleadservices.com", "adservice.google.com",
        "adnxs.com", "taboola.com", "outbrain.com", "popads.net", "propellerads.com", "exoclick.com",
        "juicyads.com", "adsterra.com", "mgid.com", "revcontent.com", "onclickads.net", "pubmatic.com",
    )

    fun isAd(url: String): Boolean {
        val h = host(url)
        return adHosts.any { h == it || h.endsWith(".$it") }
    }
}

/** Human-readable byte, speed and ETA formatting. */
fun fmtBytes(b: Long): String {
    if (b < 1024) return "$b B"
    val u = arrayOf("KB", "MB", "GB", "TB")
    var v = b / 1024.0
    var i = 0
    while (v >= 1024 && i < u.lastIndex) { v /= 1024; i++ }
    return String.format(Locale.US, "%.1f %s", v, u[i])
}

fun fmtSpeed(bps: Long): String = if (bps <= 0) "" else fmtBytes(bps) + "/s"

fun fmtEta(sec: Long): String {
    if (sec < 0) return ""
    val h = sec / 3600; val m = (sec % 3600) / 60; val s = sec % 60
    return if (h > 0) "${h}h ${m}m" else if (m > 0) "${m}m ${s}s" else "${s}s"
}

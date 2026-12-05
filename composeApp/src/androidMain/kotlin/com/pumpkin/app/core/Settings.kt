package com.pumpkin.app.core

import android.content.Context
import android.content.SharedPreferences

/**
 * All user settings in one place, persisted in SharedPreferences.
 * Organized by the settings screen sections; every field has a safe default.
 */
class Settings(ctx: Context) {
    private val p: SharedPreferences = ctx.getSharedPreferences("pumpkin", Context.MODE_PRIVATE)

    private fun bool(key: String, def: Boolean) = p.getBoolean(key, def)
    private fun int(key: String, def: Int) = p.getInt(key, def)
    private fun str(key: String, def: String) = p.getString(key, def) ?: def
    private fun long(key: String, def: Long) = p.getLong(key, def)

    // ------------------------------------------------------------ Engine

    /** How many downloads may run at the same time (1..10). */
    var maxConcurrent: Int get() = int("maxConcurrent", 3); set(v) = p.edit().putInt("maxConcurrent", v).apply()
    /** Default connection count per new download (1..32). */
    var segments: Int get() = int("segments", 8); set(v) = p.edit().putInt("segments", v).apply()
    /** Retry attempts per part (0 = unlimited). */
    var retries: Int get() = int("retries", 6); set(v) = p.edit().putInt("retries", v).apply()
    /** Seconds to wait between retries. */
    var retryDelay: Int get() = int("retryDelay", 2); set(v) = p.edit().putInt("retryDelay", v).apply()
    /** Re-queue only when the network is unmetered (Wi-Fi-like). */
    var wifiOnly: Boolean get() = bool("wifiOnly", false); set(v) = p.edit().putBoolean("wifiOnly", v).apply()

    // ------------------------------------------------------------ Network

    /** Global speed cap in KB/s (0 = unlimited). */
    var speedLimitKbps: Int get() = int("speedLimitKbps", 0); set(v) = p.edit().putInt("speedLimitKbps", v).apply()
    /** HTTP/HTTPS/SOCKS5 proxy URL ("" = none). */
    var proxy: String get() = str("proxy", ""); set(v) = p.edit().putString("proxy", v).apply()
    /** Custom User-Agent ("" = default tool agent). */
    var userAgent: String get() = str("ua", ""); set(v) = p.edit().putString("ua", v).apply()
    /** When off, TLS certificate errors are ignored (self-signed servers). */
    var verifySsl: Boolean get() = bool("verifySsl", true); set(v) = p.edit().putBoolean("verifySsl", v).apply()
    /** Treat the connection as metered until told otherwise. */
    var meteredOverride: Boolean get() = bool("meteredOverride", false); set(v) = p.edit().putBoolean("meteredOverride", v).apply()

    // ------------------------------------------------------------ Browser

    /** Host-based ad blocking in the built-in browser. */
    var adblock: Boolean get() = bool("adblock", true); set(v) = p.edit().putBoolean("adblock", v).apply()
    /** Offer a copied link when the app gains focus. */
    var clipboardWatch: Boolean get() = bool("clip", true); set(v) = p.edit().putBoolean("clip", v).apply()
    /** Desktop mode for pages that block mobile versions. */
    var browserDesktop: Boolean get() = bool("browserDesktop", false); set(v) = p.edit().putBoolean("browserDesktop", v).apply()
    /** Keep third-party cookies enabled in the built-in browser. */
    var thirdPartyCookies: Boolean get() = bool("thirdPartyCookies", true); set(v) = p.edit().putBoolean("thirdPartyCookies", v).apply()

    // ------------------------------------------------------------ Notifications

    /** Progress notification while downloading. */
    var notifyProgress: Boolean get() = bool("notifyProgress", true); set(v) = p.edit().putBoolean("notifyProgress", v).apply()
    /** Sound on completion. */
    var notifyDone: Boolean get() = bool("notifyDone", true); set(v) = p.edit().putBoolean("notifyDone", v).apply()
    /** Vibrate on completion and on errors. */
    var notifyVibrate: Boolean get() = bool("notifyVibrate", false); set(v) = p.edit().putBoolean("notifyVibrate", v).apply()

    // ------------------------------------------------------------ Appearance

    /** themeMode: system | light | dark | amoled. */
    var themeMode: String get() = str("themeMode", "system"); set(v) = p.edit().putString("themeMode", v).apply()
    /** Accent name or "dynamic" for Material You. */
    var themeAccent: String get() = str("themeAccent", "PUMPKIN"); set(v) = p.edit().putString("themeAccent", v).apply()
    /** Use the wallpaper-derived palette (Android 12+). */
    var themeDynamic: Boolean get() = bool("themeDynamic", false); set(v) = p.edit().putBoolean("themeDynamic", v).apply()

    // ------------------------------------------------------------ Behavior

    /** Keep a partially downloaded file when removing an item. */
    var keepPartialOnRemove: Boolean get() = bool("keepPartialOnRemove", true); set(v) = p.edit().putBoolean("keepPartialOnRemove", v).apply()
    /** Auto-retry failed items once the network returns. */
    var autoRetry: Boolean get() = bool("autoRetry", true); set(v) = p.edit().putBoolean("autoRetry", v).apply()
    /** Write the URL of every finished item to a history file. */
    var historyLog: Boolean get() = bool("historyLog", true); set(v) = p.edit().putBoolean("historyLog", v).apply()
}

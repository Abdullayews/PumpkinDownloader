package com.pumpkin.app.core

import android.content.Context
import android.content.SharedPreferences

/**
 * User settings stored in SharedPreferences. Keeps the same key set as the
 * Android app expects; defaults favour speed with sensible safety margins.
 */
class Settings(ctx: Context) {
    private val p: SharedPreferences = ctx.getSharedPreferences("pumpkin", Context.MODE_PRIVATE)

    var maxConcurrent: Int get() = p.getInt("maxConcurrent", 3); set(v) = p.edit().putInt("maxConcurrent", v).apply()
    var segments: Int get() = p.getInt("segments", 8); set(v) = p.edit().putInt("segments", v).apply()
    var speedLimitKbps: Int get() = p.getInt("speedLimitKbps", 0); set(v) = p.edit().putInt("speedLimitKbps", v).apply()
    var wifiOnly: Boolean get() = p.getBoolean("wifiOnly", false); set(v) = p.edit().putBoolean("wifiOnly", v).apply()
    var proxy: String get() = p.getString("proxy", "") ?: ""; set(v) = p.edit().putString("proxy", v).apply()
    var userAgent: String get() = p.getString("ua", "") ?: ""; set(v) = p.edit().putString("ua", v).apply()
    var verifySsl: Boolean get() = p.getBoolean("verifySsl", true); set(v) = p.edit().putBoolean("verifySsl", v).apply()
    var retries: Int get() = p.getInt("retries", 6); set(v) = p.edit().putInt("retries", v).apply()
    var clipboardWatch: Boolean get() = p.getBoolean("clip", true); set(v) = p.edit().putBoolean("clip", v).apply()
    var adblock: Boolean get() = p.getBoolean("adblock", true); set(v) = p.edit().putBoolean("adblock", v).apply()
    var notifyDone: Boolean get() = p.getBoolean("notifyDone", true); set(v) = p.edit().putBoolean("notifyDone", v).apply()
    var theme: String get() = p.getString("theme", "system") ?: "system"; set(v) = p.edit().putString("theme", v).apply()
}

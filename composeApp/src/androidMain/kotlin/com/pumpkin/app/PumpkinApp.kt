package com.pumpkin.app

import android.app.Application
import com.pumpkin.app.core.DownloadManager

/**
 * Application entry point: initializes the download manager (and the Rust
 * engine behind it) once, off the UI path as far as possible.
 */
class PumpkinApp : Application() {
    override fun onCreate() {
        super.onCreate()
        DownloadManager.init(this)
    }
}

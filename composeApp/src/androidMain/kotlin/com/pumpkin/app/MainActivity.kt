package com.pumpkin.app

import android.Manifest
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.os.Build
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import com.pumpkin.app.core.DownloadManager
import com.pumpkin.app.service.Notifs
import com.pumpkin.app.ui.AppRoot
import com.pumpkin.app.ui.PumpkinTheme
import com.pumpkin.app.util.Links

class MainActivity : ComponentActivity() {
    private var prefill by mutableStateOf<String?>(null)
    private var lastClip = ""

    private val notifPermission = registerForActivityResult(ActivityResultContracts.RequestPermission()) {}

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        Notifs.ensureChannels(this)
        if (Build.VERSION.SDK_INT >= 33) notifPermission.launch(Manifest.permission.POST_NOTIFICATIONS)
        handle(intent)
        setContent {
            // Collecting themeTick makes every theme change recompose instantly.
            @Suppress("UNUSED_EXPRESSION")
            val tick by DownloadManager.themeTick.collectAsState()
            tick.let { }
            val s = DownloadManager.settings
            PumpkinTheme(modeName = s.themeMode, accentName = s.themeAccent, useDynamic = s.themeDynamic) {
                AppRoot(
                    prefill = prefill,
                    onPrefillConsumed = { prefill = null },
                    onOpenAdd = { prefill = it },
                )
            }
        }
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        handle(intent)
    }

    @Suppress("DEPRECATION")
    override fun onWindowFocusChanged(hasFocus: Boolean) {
        super.onWindowFocusChanged(hasFocus)
        // Clipboard can only be read while the app is focused (Android 10+).
        if (hasFocus && DownloadManager.settings.clipboardWatch && prefill == null) {
            val cm = getSystemService(Context.CLIPBOARD_SERVICE) as ClipboardManager
            val t = cm.primaryClip?.takeIf { it.itemCount > 0 }?.getItemAt(0)?.text?.toString().orEmpty()
            if (t.isNotBlank() && t != lastClip && Links.extract(t).isNotEmpty()) {
                lastClip = t
                prefill = t
            }
        }
    }

    private fun handle(i: Intent?) {
        i ?: return
        when (i.action) {
            Intent.ACTION_SEND -> i.getStringExtra(Intent.EXTRA_TEXT)?.let { prefill = it }
            Intent.ACTION_VIEW -> i.data?.let { d ->
                prefill = if (d.scheme == "pumpkin") d.getQueryParameter("url").orEmpty() else d.toString()
            }
        }
    }
}

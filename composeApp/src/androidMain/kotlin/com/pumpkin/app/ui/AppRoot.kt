package com.pumpkin.app.ui

import androidx.compose.foundation.layout.padding
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Download
import androidx.compose.material.icons.filled.History
import androidx.compose.material.icons.filled.Public
import androidx.compose.material.icons.filled.Settings
import androidx.compose.material3.Icon
import androidx.compose.material3.NavigationBar
import androidx.compose.material3.NavigationBarItem
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier

/**
 * Root layout: bottom navigation between Downloads, Browser and Settings,
 * plus the Add dialog overlay used by every entry point.
 */
@Composable
fun AppRoot(
    prefill: String?,
    onPrefillConsumed: () -> Unit,
    onOpenAdd: (String) -> Unit,
) {
    var tab by remember { mutableIntStateOf(0) }

    Scaffold(
        bottomBar = {
            NavigationBar {
                NavigationBarItem(tab == 0, { tab = 0 }, { Icon(Icons.Default.Download, null) }, label = { Text("Downloads") })
                NavigationBarItem(tab == 1, { tab = 1 }, { Icon(Icons.Default.Public, null) }, label = { Text("Browser") })
                NavigationBarItem(tab == 2, { tab = 2 }, { Icon(Icons.Default.History, null) }, label = { Text("History") })
                NavigationBarItem(tab == 3, { tab = 3 }, { Icon(Icons.Default.Settings, null) }, label = { Text("Settings") })
            }
        },
    ) { pad ->
        val m = Modifier.padding(pad)
        when (tab) {
            0 -> DownloadsScreen(m, onAdd = { onOpenAdd("") })
            1 -> BrowserScreen(m, onDownload = { onOpenAdd(it) })
            2 -> HistoryScreen(m)
            else -> SettingsScreen(m)
        }
    }

    if (prefill != null) {
        AddDialog(
            prefill = prefill,
            settings = com.pumpkin.app.core.DownloadManager.settings,
            onDismiss = onPrefillConsumed,
            onConfirm = { opts ->
                opts.urls.forEach { url ->
                    com.pumpkin.app.core.DownloadManager.addAdvanced(
                        url = url,
                        parts = opts.parts,
                        mirrors = opts.mirrors,
                        headers = opts.headers,
                        md5 = opts.md5,
                        sha256 = opts.sha256,
                        cookieJar = opts.cookieJar,
                    )
                }
                if (opts.scheduledAt > 0) {
                    // Scheduled start: queue everything but leave it paused,
                    // then let the alarm fire and resume when the time comes.
                    com.pumpkin.app.core.DownloadManager.pauseAll()
                    com.pumpkin.app.service.ScheduleReceiver.schedule(
                        com.pumpkin.app.core.DownloadManager.app,
                        opts.scheduledAt,
                    )
                }
                onPrefillConsumed()
                tab = 0
            },
        )
    }
}

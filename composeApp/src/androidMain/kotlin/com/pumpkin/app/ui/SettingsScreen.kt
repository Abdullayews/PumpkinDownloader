package com.pumpkin.app.ui

import android.os.Build
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import kotlinx.coroutines.launch
import kotlinx.coroutines.Dispatchers
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.FilterChip
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Slider
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.unit.dp
import com.pumpkin.app.core.DownloadManager

/** A titled settings card: visually grouped sections. */
@Composable
private fun Section(title: String, content: @Composable () -> Unit) {
    Column(Modifier.fillMaxWidth().padding(top = 18.dp)) {
        Text(
            title,
            color = MaterialTheme.colorScheme.primary,
            style = MaterialTheme.typography.titleSmall,
            modifier = Modifier.padding(start = 4.dp, bottom = 6.dp),
        )
        Column(
            Modifier.fillMaxWidth().clip(MaterialTheme.shapes.large)
                .background(MaterialTheme.colorScheme.surfaceVariant.copy(alpha = 0.45f))
                .padding(horizontal = 16.dp, vertical = 8.dp),
        ) { content() }
    }
}

@Composable
private fun SwitchRow(label: String, value: Boolean, onChange: (Boolean) -> Unit) {
    Row(
        Modifier.fillMaxWidth().padding(vertical = 6.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.SpaceBetween,
    ) {
        Text(label, Modifier.weight(1f), style = MaterialTheme.typography.bodyMedium)
        Switch(value, { onChange(it) })
    }
}

@Composable
private fun SliderRow(label: String, value: Int, range: IntRange, format: (Int) -> String, onChange: (Int) -> Unit) {
    var v by remember(value) { mutableStateOf(value.toFloat()) }
    Text("$label: ${format(v.toInt())}", style = MaterialTheme.typography.bodyMedium, modifier = Modifier.padding(top = 8.dp))
    Slider(
        v, { v = it },
        valueRange = range.first.toFloat()..range.last.toFloat(),
        steps = if (range.last - range.first > 1) range.last - range.first - 1 else 0,
        onValueChangeFinished = { onChange(v.toInt()) },
    )
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
fun SettingsScreen(modifier: Modifier) {
    val s = DownloadManager.settings
    val scope = androidx.compose.runtime.rememberCoroutineScope()
    var proxyDialog by remember { mutableStateOf(false) }
    var uaDialog by remember { mutableStateOf(false) }
    var aboutDialog by remember { mutableStateOf(false) }
    var restoreDialog by remember { mutableStateOf(false) }
    var msgBackup by remember { mutableStateOf("") }

    Column(
        modifier.verticalScroll(rememberScrollState()).padding(16.dp),
        verticalArrangement = Arrangement.spacedBy(2.dp),
    ) {
        Text("Settings", style = MaterialTheme.typography.headlineMedium)

        // ------------------------------------------------------ Engine
        Section("Engine") {
            SliderRow("Parallel downloads", s.maxConcurrent, 1..8, { "$it" }) { s.maxConcurrent = it; DownloadManager.applyConcurrency() }
            SliderRow("Connections per file", s.segments, 1..32, { "$it" }) { s.segments = it }
            SliderRow("Retry attempts", s.retries, 0..15, { if (it == 0) "unlimited" else "$it" }) { s.retries = it }
            SliderRow("Retry delay", s.retryDelay, 1..30, { "${it}s" }) { s.retryDelay = it }
            HorizontalDivider(color = MaterialTheme.colorScheme.outline.copy(alpha = 0.3f), modifier = Modifier.padding(vertical = 4.dp))
            SwitchRow("Keep partial file when removing", s.keepPartialOnRemove) { s.keepPartialOnRemove = it }
            SwitchRow("Auto-retry when network returns", s.autoRetry) { s.autoRetry = it }
        }

        // ------------------------------------------------------ Network
        Section("Network") {
            SwitchRow("Download only on unmetered networks", s.wifiOnly) { s.wifiOnly = it }
            SwitchRow("Verify TLS certificates", s.verifySsl) { s.verifySsl = it; DownloadManager.applyNetworkConfig() }
            Row(
                Modifier.fillMaxWidth().clickable { proxyDialog = true }.padding(vertical = 10.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.SpaceBetween,
            ) {
                Text("Proxy", Modifier.weight(1f), style = MaterialTheme.typography.bodyMedium)
                Text(if (s.proxy.isBlank()) "None" else "Set", color = MaterialTheme.colorScheme.primary, style = MaterialTheme.typography.bodyMedium)
            }
            Row(
                Modifier.fillMaxWidth().clickable { uaDialog = true }.padding(vertical = 4.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.SpaceBetween,
            ) {
                Text("User-Agent", Modifier.weight(1f), style = MaterialTheme.typography.bodyMedium)
                Text(if (s.userAgent.isBlank()) "Default" else "Custom", color = MaterialTheme.colorScheme.primary, style = MaterialTheme.typography.bodyMedium)
            }
            HorizontalDivider(color = MaterialTheme.colorScheme.outline.copy(alpha = 0.3f), modifier = Modifier.padding(vertical = 4.dp))
            Text("Global speed limit", style = MaterialTheme.typography.bodyMedium, modifier = Modifier.padding(top = 8.dp))
            FlowRow(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                listOf(
                    0 to "Unlimited", 64 to "64 KB/s", 256 to "256 KB/s",
                    1024 to "1 MB/s", 4096 to "4 MB/s", 10240 to "10 MB/s",
                ).forEach { (k, label) ->
                    FilterChip(s.speedLimitKbps == k, { s.speedLimitKbps = k }, { Text(label) })
                }
            }
        }

        // ------------------------------------------------------ Browser
        Section("Built-in browser") {
            SwitchRow("Block ad hosts", s.adblock) { s.adblock = it }
            SwitchRow("Third-party cookies", s.thirdPartyCookies) { s.thirdPartyCookies = it }
            SwitchRow("Desktop mode", s.browserDesktop) { s.browserDesktop = it }
            SwitchRow("Offer copied links", s.clipboardWatch) { s.clipboardWatch = it }
        }

        // ------------------------------------------------------ Notifications
        Section("Notifications") {
            SwitchRow("Progress notification", s.notifyProgress) { s.notifyProgress = it }
            SwitchRow("Notify on completion", s.notifyDone) { s.notifyDone = it }
            SwitchRow("Vibrate on completion", s.notifyVibrate) { s.notifyVibrate = it }
        }

        // ------------------------------------------------------ Appearance
        Section("Appearance") {
            Text("Theme", style = MaterialTheme.typography.bodyMedium, modifier = Modifier.padding(top = 8.dp))
            FlowRow(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                listOf("system" to "System", "light" to "Light", "dark" to "Dark", "amoled" to "AMOLED").forEach { (k, label) ->
                    FilterChip(s.themeMode == k, { s.themeMode = k; DownloadManager.notifyThemeChanged() }, { Text(label) })
                }
            }
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
                HorizontalDivider(color = MaterialTheme.colorScheme.outline.copy(alpha = 0.3f), modifier = Modifier.padding(vertical = 4.dp))
                SwitchRow("Use wallpaper colors (Material You)", s.themeDynamic) { s.themeDynamic = it; DownloadManager.notifyThemeChanged() }
            }
            if (!s.themeDynamic) {
                Text("Accent", style = MaterialTheme.typography.bodyMedium, modifier = Modifier.padding(top = 8.dp))
                FlowRow(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                    Accent.entries.forEach { a ->
                        val selected = s.themeAccent.equals(a.name, true)
                        Box(
                            Modifier.size(34.dp).clip(CircleShape)
                                .background(a.light)
                                .border(
                                    width = if (selected) 3.dp else 1.dp,
                                    color = if (selected) MaterialTheme.colorScheme.onSurface else MaterialTheme.colorScheme.outline,
                                    shape = CircleShape,
                                )
                                .clickable { s.themeAccent = a.name; DownloadManager.notifyThemeChanged() },
                        )
                    }
                }
            }
        }

        // ------------------------------------------------------ Behavior
        Section("Behavior") {
            SwitchRow("Keep download history", s.historyLog) { s.historyLog = it }
        }

        // ------------------------------------------------- Backup
        Section("Backup and restore") {
            Row(Modifier.fillMaxWidth().padding(vertical = 6.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                Button(onClick = {
                    msgBackup = "Exporting..."
                    scope.launch(Dispatchers.IO) {
                        val dir = java.io.File(
                            android.os.Environment.getExternalStoragePublicDirectory(
                                android.os.Environment.DIRECTORY_DOWNLOADS
                            ), "Pumpkin"
                        )
                        dir.mkdirs()
                        val f = java.io.File(dir, "pumpkin-backup-${System.currentTimeMillis()}.json")
                        val ok = DownloadManager.exportBackupTo(f.absolutePath) > 0
                        msgBackup = if (ok) "Backup saved to ${f.name}" else "Export failed"
                    }
                }, Modifier.weight(1f)) { Text("Export backup") }
                Button(onClick = { restoreDialog = true }, Modifier.weight(1f)) { Text("Restore") }
            }
            Text(
                "One file with the queue and history. Restored items are paused.",
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            if (msgBackup.isNotBlank()) Text(msgBackup, style = MaterialTheme.typography.bodySmall)
        }

        // ------------------------------------------------------ About
        Section("About") {
            Row(
                Modifier.fillMaxWidth().clickable { aboutDialog = true }.padding(vertical = 10.dp),
                horizontalArrangement = Arrangement.SpaceBetween,
            ) {
                Text("About this app", Modifier.weight(1f), style = MaterialTheme.typography.bodyMedium)
                Text(">", color = MaterialTheme.colorScheme.primary, style = MaterialTheme.typography.bodyMedium)
            }
            Text(
                "Files are saved to the app's Downloads folder.",
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
    }

    if (restoreDialog) {
        TextFieldDialog(
            title = "Restore backup",
            label = "Path to pumpkin-backup .json file",
            initial = "",
            onDismiss = { restoreDialog = false },
            onConfirm = { path ->
                restoreDialog = false
                scope.launch(Dispatchers.IO) {
                    val n = DownloadManager.importBackupFrom(path)
                    msgBackup = if (n > 0) "Restored $n items (paused)" else "Restore failed"
                }
            },
        )
    }

    if (proxyDialog) {
        TextFieldDialog(
            title = "Proxy",
            label = "http:// or socks5:// host:port",
            initial = s.proxy,
            onDismiss = { proxyDialog = false },
            onConfirm = { s.proxy = it; proxyDialog = false; DownloadManager.applyNetworkConfig() },
        )
    }
    if (uaDialog) {
        TextFieldDialog(
            title = "User-Agent",
            label = "Custom User-Agent string",
            initial = s.userAgent,
            onDismiss = { uaDialog = false },
            onConfirm = { s.userAgent = it; uaDialog = false; DownloadManager.applyNetworkConfig() },
        )
    }
    if (aboutDialog) {
        AlertDialog(
            onDismissRequest = { aboutDialog = false },
            title = { Text("Pumpkin") },
            text = {
                Text(
                    "A download manager with a segmented download core.\n\n" +
                        "Files land in the app's Downloads folder.\n" +
                        "Licensed under GPL-3.0-or-later.",
                )
            },
            confirmButton = { TextButton({ aboutDialog = false }) { Text("Close") } },
        )
    }
}

@Composable
private fun TextFieldDialog(
    title: String,
    label: String,
    initial: String,
    onDismiss: () -> Unit,
    onConfirm: (String) -> Unit,
) {
    var text by remember { mutableStateOf(initial) }
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(title) },
        text = {
            OutlinedTextField(text, { text = it }, Modifier.fillMaxWidth(), label = { Text(label) }, singleLine = true)
        },
        confirmButton = { TextButton({ onConfirm(text) }) { Text("Save") } },
        dismissButton = { TextButton(onDismiss) { Text("Cancel") } },
    )
}

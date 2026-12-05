package com.pumpkin.app.ui

import android.app.Activity
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.FilterChip
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Slider
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import com.pumpkin.app.core.DownloadManager

@Composable
private fun Section(title: String) = Text(
    title, color = MaterialTheme.colorScheme.primary,
    style = MaterialTheme.typography.titleSmall,
    modifier = Modifier.padding(top = 12.dp),
)

@Composable
private fun SwitchRow(label: String, value: Boolean, onChange: (Boolean) -> Unit) {
    var v by remember { mutableStateOf(value) }
    Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.SpaceBetween) {
        Text(label, Modifier.weight(1f)); Switch(v, { v = it; onChange(it) })
    }
}

@Composable
private fun SliderRow(label: String, value: Int, range: IntRange, onChange: (Int) -> Unit) {
    var v by remember { mutableFloatStateOf(value.toFloat()) }
    Text("$label: ${v.toInt()}")
    Slider(
        v, { v = it },
        valueRange = range.first.toFloat()..range.last.toFloat(),
        steps = range.last - range.first - 1,
        onValueChangeFinished = { onChange(v.toInt()) },
    )
}

/**
 * Settings screen: engine limits, network rules, appearance and toggles.
 */
@OptIn(ExperimentalLayoutApi::class)
@Composable
fun SettingsScreen(modifier: Modifier) {
    val s = DownloadManager.settings
    val ctx = LocalContext.current
    var limit by remember { mutableStateOf(s.speedLimitKbps) }
    var theme by remember { mutableStateOf(s.theme) }
    var proxy by remember { mutableStateOf(s.proxy) }
    var ua by remember { mutableStateOf(s.userAgent) }

    Column(
        modifier.verticalScroll(rememberScrollState()).padding(16.dp),
        verticalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        Text("Settings", style = MaterialTheme.typography.headlineSmall)

        Section("Engine")
        SliderRow("Parallel downloads", s.maxConcurrent, 1..10) { s.maxConcurrent = it }
        SliderRow("Default connections per file", s.segments, 1..32) { s.segments = it }
        SliderRow("Retries", s.retries, 0..15) { s.retries = it }

        Section("Network")
        SwitchRow("Wi-Fi / unmetered only", s.wifiOnly) { s.wifiOnly = it }
        OutlinedTextField(
            proxy, { proxy = it; s.proxy = it }, Modifier.fillMaxWidth(),
            label = { Text("Proxy (http://, socks5://host:port)") }, singleLine = true,
        )
        OutlinedTextField(
            ua, { ua = it; s.userAgent = it }, Modifier.fillMaxWidth(),
            label = { Text("Custom User-Agent (optional)") }, singleLine = true,
        )
        Text("Global speed limit")
        FlowRow(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
            listOf(
                0 to "Unlimited", 256 to "256 KB/s", 512 to "512 KB/s",
                1024 to "1 MB/s", 2048 to "2 MB/s", 5120 to "5 MB/s",
            ).forEach { (k, label) ->
                FilterChip(limit == k, { limit = k; s.speedLimitKbps = k }, { Text(label) })
            }
        }

        Section("Browser and integration")
        SwitchRow("Block ads in built-in browser", s.adblock) { s.adblock = it }
        SwitchRow("Offer copied links on app open", s.clipboardWatch) { s.clipboardWatch = it }
        SwitchRow("Notify when a download finishes", s.notifyDone) { s.notifyDone = it }

        Section("Appearance")
        FlowRow(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
            listOf("system", "dark", "light").forEach { t ->
                FilterChip(theme == t, { theme = t; s.theme = t; (ctx as? Activity)?.recreate() }, { Text(t) })
            }
        }
        Text(
            "Files are saved to the app's Downloads folder.",
            style = MaterialTheme.typography.bodySmall,
            modifier = Modifier.padding(top = 12.dp),
        )
    }
}

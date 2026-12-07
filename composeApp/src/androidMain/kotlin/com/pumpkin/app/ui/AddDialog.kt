package com.pumpkin.app.ui

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.FilterChip
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Slider
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import com.pumpkin.app.core.DownloadManager
import com.pumpkin.app.core.Settings
import com.pumpkin.app.util.Links
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.withContext
import java.util.Calendar

/** Expanded options gathered by the Add dialog. */
data class AddOptions(
    val urls: List<String>,
    val parts: Int,
    val mirrors: String,      // JSON array
    val headers: String,     // JSON array of [name, value]
    val md5: String,
    val sha256: String,
    val cookieJar: String,   // path to a Netscape cookies.txt
    val scheduledAt: Long,   // 0 = start now
)

/**
 * The "Add download" dialog: one or many links, connection count, schedule,
 * and an advanced section (mirrors, headers, hashes, cookie file).
 */
@OptIn(ExperimentalLayoutApi::class)
@Composable
fun AddDialog(
    prefill: String,
    settings: Settings,
    onDismiss: () -> Unit,
    onConfirm: (AddOptions) -> Unit,
) {
    var text by remember { mutableStateOf(prefill) }
    var parts by remember { mutableFloatStateOf(settings.segments.toFloat()) }
    var schedule by remember { mutableStateOf(0) }
    var showAdv by remember { mutableStateOf(false) }
    var info by remember { mutableStateOf("") }

    // Advanced fields
    var mirrors by remember { mutableStateOf("") }
    var headerName by remember { mutableStateOf("") }
    var headerValue by remember { mutableStateOf("") }
    var headers by remember { mutableStateOf(listOf<Pair<String, String>>()) }
    var md5 by remember { mutableStateOf("") }
    var sha256 by remember { mutableStateOf("") }
    var cookieJar by remember { mutableStateOf("") }

    val urls = Links.extract(text)
    val single = urls.singleOrNull()

    // Probe the single URL so the user sees size/resumability before starting.
    // Magnets, .torrent files and .m3u8 playlists skip the HTTP probe.
    LaunchedEffect(single) {
        info = ""
        if (single == null) return@LaunchedEffect
        if (com.pumpkin.app.util.Links.isDirectSource(single)) {
            info = when {
                single.startsWith("magnet:", true) -> "Magnet link - the torrent engine will resolve metadata"
                single.endsWith(".torrent", true) -> "Torrent file - the torrent engine will read it"
                else -> "HLS playlist - segments will be joined into one file"
            }
            return@LaunchedEffect
        }
        delay(400)
        info = "Analysing..."
        info = withContext(Dispatchers.IO) {
            runCatching {
                val p = org.json.JSONObject(DownloadManager.core.probe(single))
                if (p.has("error")) "Cannot analyse: ${p.getString("error")}"
                else {
                    val size = p.optLong("size", 0L)
                    val resumable = p.optBoolean("accepts_ranges", false)
                    val sizeText = if (size > 0) com.pumpkin.app.util.fmtBytes(size) else "unknown size"
                    val mode = if (resumable) "multi-connection" else "single connection"
                    "$sizeText - $mode - ready to start"
                }
            }.getOrElse { "Cannot analyse: ${it.message}" }
        }
    }

    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text("Add download") },
        text = {
            Column(
                Modifier.verticalScroll(rememberScrollState()),
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                OutlinedTextField(
                    text, { text = it }, Modifier.fillMaxWidth(), minLines = 2, maxLines = 5,
                    label = { Text("Link(s) - one or many") },
                )
                if (urls.size > 1) {
                    Text("${urls.size} links detected (batch)", style = MaterialTheme.typography.labelMedium)
                }
                if (info.isNotBlank()) Text(info, style = MaterialTheme.typography.bodySmall)
                Text("Connections: ${parts.toInt()}", style = MaterialTheme.typography.labelMedium)
                Slider(parts, { parts = it }, valueRange = 1f..32f, steps = 30)

                Text("Start", style = MaterialTheme.typography.labelMedium)
                FlowRow(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                    listOf("Now", "In 30 min", "In 1 h", "Tonight 02:00").forEachIndexed { i, label ->
                        FilterChip(schedule == i, { schedule = i }, { Text(label) })
                    }
                }

                Text(
                    if (showAdv) "Hide advanced" else "Advanced (mirrors, headers, integrity)",
                    color = MaterialTheme.colorScheme.primary,
                    style = MaterialTheme.typography.labelMedium,
                    modifier = Modifier
                        .padding(top = 4.dp)
                        .clickable { showAdv = !showAdv },
                )

                if (showAdv) {
                    HorizontalDivider(color = MaterialTheme.colorScheme.outline.copy(alpha = 0.3f))
                    OutlinedTextField(
                        mirrors, { mirrors = it }, Modifier.fillMaxWidth(),
                        label = { Text("Mirror URLs (one per line)") },
                    )
                    OutlinedTextField(
                        headerName, { headerName = it }, Modifier.fillMaxWidth(),
                        label = { Text("Header name (e.g. Authorization)") }, singleLine = true,
                    )
                    OutlinedTextField(
                        headerValue, { headerValue = it }, Modifier.fillMaxWidth(),
                        label = { Text("Header value") }, singleLine = true,
                    )
                    TextButton(
                        enabled = headerName.isNotBlank(),
                        onClick = {
                            if (headerName.isNotBlank()) {
                                headers = headers + (headerName.trim() to headerValue.trim())
                                headerName = ""; headerValue = ""
                            }
                        },
                    ) { Text("Add header") }
                    if (headers.isNotEmpty()) {
                        Text(headers.joinToString("\n") { (n, v) -> "$n: $v" }, style = MaterialTheme.typography.bodySmall)
                    }
                    OutlinedTextField(
                        md5, { md5 = it }, Modifier.fillMaxWidth(),
                        label = { Text("Expected MD5 (optional)") }, singleLine = true,
                    )
                    OutlinedTextField(
                        sha256, { sha256 = it }, Modifier.fillMaxWidth(),
                        label = { Text("Expected SHA-256 (optional)") }, singleLine = true,
                    )
                    OutlinedTextField(
                        cookieJar, { cookieJar = it }, Modifier.fillMaxWidth(),
                        label = { Text("Cookies file path (Netscape format, optional)") }, singleLine = true,
                    )
                }
            }
        },
        confirmButton = {
            TextButton(enabled = urls.isNotEmpty(), onClick = {
                val at = when (schedule) {
                    1 -> System.currentTimeMillis() + 30 * 60_000
                    2 -> System.currentTimeMillis() + 60 * 60_000
                    3 -> Calendar.getInstance().apply {
                        set(Calendar.HOUR_OF_DAY, 2); set(Calendar.MINUTE, 0); set(Calendar.SECOND, 0)
                        if (timeInMillis < System.currentTimeMillis()) add(Calendar.DAY_OF_YEAR, 1)
                    }.timeInMillis
                    else -> 0L
                }
                val mirrorsJson = org.json.JSONArray().apply {
                    mirrors.lines().map { it.trim() }.filter { it.isNotEmpty() }.forEach { put(it) }
                }.toString()
                val headersJson = org.json.JSONArray().apply {
                    headers.forEach { (n, v) -> put(org.json.JSONArray().put(n).put(v)) }
                }.toString()
                onConfirm(
                    AddOptions(
                        urls = urls,
                        parts = parts.toInt(),
                        mirrors = mirrorsJson,
                        headers = headersJson,
                        md5 = md5.trim(),
                        sha256 = sha256.trim(),
                        cookieJar = cookieJar.trim(),
                        scheduledAt = at,
                    )
                )
            }) { Text(if (schedule == 0) "Download" else "Schedule") }
        },
        dismissButton = { TextButton(onDismiss) { Text("Cancel") } },
    )
}

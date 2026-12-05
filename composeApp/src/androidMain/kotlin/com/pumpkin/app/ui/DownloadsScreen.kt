package com.pumpkin.app.ui

import android.content.Intent
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.tween
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.OpenInNew
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.filled.ClearAll
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.Delete
import androidx.compose.material.icons.filled.Pause
import androidx.compose.material.icons.filled.PlayArrow
import androidx.compose.material.icons.filled.Refresh
import androidx.compose.material.icons.filled.Search
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.pumpkin.app.core.DownloadManager
import com.pumpkin.app.util.fmtBytes
import com.pumpkin.app.util.fmtEta
import com.pumpkin.app.util.fmtSpeed
import com.pumpkin.core.DownloadRow
import java.io.File

private val filters = listOf("All", "Active", "Queued", "Done", "Failed")
private val sorts = listOf("Newest", "Oldest", "Largest", "Smallest", "Name")

/**
 * The main queue screen: status filters, live speed summary, search,
 * sort ordering and per-item cards with progress and actions.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun DownloadsScreen(modifier: Modifier, onAdd: () -> Unit) {
    val items by DownloadManager.items.collectAsState()
    val speeds by DownloadManager.speeds.collectAsState()
    var filter by remember { mutableStateOf("All") }
    var sort by remember { mutableStateOf("Newest") }
    var query by remember { mutableStateOf("") }
    var searching by remember { mutableStateOf(false) }
    var detailsFor by remember { mutableStateOf<DownloadRow?>(null) }

    val shown = items
        .filter {
            val matchesQuery = query.isBlank() ||
                it.outPath.substringAfterLast('/').contains(query, ignoreCase = true) ||
                it.id.contains(query, ignoreCase = true)
            val matchesFilter = when (filter) {
                "Active" -> it.state == "running"
                "Queued" -> it.state == "queued" || it.state == "paused"
                "Done" -> it.state == "completed"
                "Failed" -> it.state == "failed"
                else -> true
            }
            matchesQuery && matchesFilter
        }
        .sortedWith(
            comparatorFor(sort)
        )
    val speed = items.filter { it.state == "running" }.sumOf { speeds[it.id]?.first ?: 0L }
    val active = items.count { it.state == "running" }

    Scaffold(
        modifier = modifier,
        topBar = {
            TopAppBar(
                title = { Text("Pumpkin") },
                actions = {
                    IconButton({ searching = !searching; if (!searching) query = "" }) {
                        Icon(Icons.Default.Search, "Search")
                    }
                    IconButton({ DownloadManager.pauseAll() }) { Icon(Icons.Default.Pause, "Pause all") }
                    IconButton({ DownloadManager.resumeAll() }) { Icon(Icons.Default.PlayArrow, "Resume all") }
                    IconButton({ DownloadManager.removeAll("completed") }) {
                        Icon(Icons.Default.ClearAll, "Clear completed")
                    }
                },
            )
        },
        floatingActionButton = { FloatingActionButton(onAdd) { Icon(Icons.Default.Add, "Add") } },
    ) { pad ->
        Column(Modifier.padding(pad).fillMaxSize()) {
            if (active > 0 && speed > 0) {
                Text(
                    "$active active - ${fmtSpeed(speed)}",
                    style = MaterialTheme.typography.labelMedium,
                    modifier = Modifier.padding(start = 16.dp, bottom = 4.dp),
                )
            }
            if (searching) {
                OutlinedTextField(
                    query, { query = it },
                    Modifier.fillMaxWidth().padding(horizontal = 12.dp),
                    singleLine = true,
                    placeholder = { Text("Search downloads") },
                    keyboardOptions = KeyboardOptions(imeAction = ImeAction.Search),
                    leadingIcon = { Icon(Icons.Default.Search, null) },
                )
            }
            Row(
                Modifier.padding(horizontal = 12.dp),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                filters.forEach { f -> FilterChip(filter == f, { filter = f }, { Text(f) }) }
            }
            Row(
                Modifier.padding(horizontal = 12.dp, vertical = 4.dp),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                sorts.forEach { s -> FilterChip(sort == s, { sort = s }, { Text(s) }) }
            }
            if (shown.isEmpty()) {
                Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
                    Text(
                        when {
                            query.isNotBlank() -> "Nothing matches \"$query\"."
                            filter == "Done" -> "No completed downloads yet."
                            filter == "Failed" -> "Nothing failed - all good."
                            filter == "Active" -> "Nothing downloading right now."
                            filter == "Queued" -> "No queued or paused items."
                            else -> "No downloads yet. Tap + or share a link to Pumpkin."
                        },
                        color = MaterialTheme.colorScheme.onSurface.copy(alpha = .6f),
                        modifier = Modifier.padding(32.dp),
                    )
                }
            } else {
                LazyColumn(
                    contentPadding = PaddingValues(12.dp),
                    verticalArrangement = Arrangement.spacedBy(10.dp),
                ) {
                    items(shown, key = { it.id }) { row ->
                        ItemCard(
                            row,
                            speeds[row.id],
                            onOpenDetails = { detailsFor = row },
                        )
                    }
                }
            }
        }
    }

    detailsFor?.let { row ->
        DetailsSheet(
            row = row,
            onDismiss = { detailsFor = null },
            onRetry = { id -> DownloadManager.resume(id) },
        )
    }
}

private fun comparatorFor(sort: String): Comparator<DownloadRow> = when (sort) {
    "Oldest" -> compareBy { it.createdAt }
    "Newest" -> compareByDescending { it.createdAt }
    "Largest" -> compareByDescending { it.total ?: it.bytesDone }
    "Smallest" -> compareBy { it.total ?: it.bytesDone }
    "Name" -> compareBy { it.outPath.substringAfterLast('/').lowercase() }
    else -> compareByDescending { it.createdAt }
}

@Composable
private fun ItemCard(row: DownloadRow, speed: Pair<Long, Long>?, onOpenDetails: () -> Unit) {
    val ctx = LocalContext.current
    val name = row.outPath.substringAfterLast('/').ifEmpty { row.id.take(8) }
    val target = if (row.total != null && row.total!! > 0) row.bytesDone.toFloat() / row.total!! else null
    // Animated progress: smooths the 250 ms engine snapshots into a fluid bar.
    val progress by animateFloatAsState(
        targetValue = (target ?: 0f).coerceIn(0f, 1f),
        animationSpec = tween(durationMillis = 400, easing = androidx.compose.animation.core.FastOutSlowInEasing),
        label = "progress",
    )

    Card(Modifier.fillMaxWidth().clickable(onClick = onOpenDetails)) {
        Column(Modifier.padding(12.dp)) {
            Text(name, maxLines = 2, overflow = TextOverflow.Ellipsis, style = MaterialTheme.typography.titleSmall)
            Text(
                stateLabel(row.state) + if (row.state == "failed" && row.failReason.isNotBlank()) " - ${row.failReason}" else "",
                style = MaterialTheme.typography.labelSmall,
                color = MaterialTheme.colorScheme.primary,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            if (row.state != "completed") {
                Box(Modifier.padding(vertical = 8.dp)) {
                    if (target != null) LinearProgressIndicator(progress = { progress }, modifier = Modifier.fillMaxWidth())
                    else LinearProgressIndicator(Modifier.fillMaxWidth())
                }
            }
            val sizeText = when {
                row.total != null && row.total!! > 0 -> "${fmtBytes(row.bytesDone)} / ${fmtBytes(row.total!!)}"
                else -> fmtBytes(row.bytesDone)
            }
            speed?.let { s ->
                if (s.first > 0) {
                    val eta = if (row.total != null && row.total!! > row.bytesDone && s.first > 0)
                        (row.total!! - row.bytesDone) / s.first else -1
                    Text("$sizeText - ${fmtSpeed(s.first)} - ${fmtEta(eta)}", style = MaterialTheme.typography.bodySmall)
                } else Text(sizeText, style = MaterialTheme.typography.bodySmall)
            } ?: Text(sizeText, style = MaterialTheme.typography.bodySmall)
            Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.End) {
                when (row.state) {
                    "running", "queued" -> IconButton({ DownloadManager.pause(row.id) }) { Icon(Icons.Default.Pause, "Pause") }
                    "paused" -> IconButton({ DownloadManager.resume(row.id) }) { Icon(Icons.Default.PlayArrow, "Resume") }
                    "failed" -> IconButton({ DownloadManager.resume(row.id) }) { Icon(Icons.Default.Refresh, "Retry") }
                    "completed" -> IconButton({
                        runCatching {
                            ctx.startActivity(Intent(Intent.ACTION_VIEW).apply {
                                setDataAndType(android.net.Uri.fromFile(File(row.outPath)), "*/*")
                                addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_ACTIVITY_NEW_TASK)
                            })
                        }
                    }) { Icon(Icons.AutoMirrored.Filled.OpenInNew, "Open") }
                }
                IconButton({ DownloadManager.remove(row.id, deleteFile = true) }) { Icon(Icons.Default.Delete, "Remove") }
            }
        }
    }
}

private fun stateLabel(s: String): String = when (s) {
    "queued" -> "queued"
    "running" -> "downloading"
    "paused" -> "paused"
    "completed" -> "completed"
    "failed" -> "failed"
    "cancelled" -> "cancelled"
    else -> s
}

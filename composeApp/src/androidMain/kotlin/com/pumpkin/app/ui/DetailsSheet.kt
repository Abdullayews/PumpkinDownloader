package com.pumpkin.app.ui

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.platform.LocalClipboardManager
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.pumpkin.app.util.fmtBytes
import com.pumpkin.core.DownloadRow

/**
 * Per-item detail sheet: URL, path, size, state and last error (when failed),
 * with quick copy actions and retry for failed items.
 */
@Composable
fun DetailsSheet(row: DownloadRow, onDismiss: () -> Unit, onRetry: (String) -> Unit) {
    val clipboard = LocalClipboardManager.current
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text("Details") },
        text = {
            Column(
                Modifier.verticalScroll(rememberScrollState()),
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                Detail("File", row.outPath.substringAfterLast('/').ifEmpty { "-" })
                Detail(
                    "Status",
                    stateLabel(row.state) + if (row.state == "failed" && row.failReason.isNotBlank()) {
                        "\n${row.failReason}"
                    } else "",
                )
                Detail(
                    "Size",
                    when {
                        row.total != null && row.total!! > 0 ->
                            "${fmtBytes(row.bytesDone)} / ${fmtBytes(row.total!!)}"
                        else -> fmtBytes(row.bytesDone)
                    },
                )
                if (row.url.isNotBlank()) {
                    Detail(
                        "Link",
                        row.url,
                        maxLines = 2,
                        onCopy = { clipboard.setText(AnnotatedString(row.url)) },
                    )
                }
                Detail("Path", row.outPath, maxLines = 2, onCopy = {
                    clipboard.setText(AnnotatedString(row.outPath))
                })
            }
        },
        confirmButton = {
            if (row.state == "failed") {
                TextButton(onClick = { onRetry(row.id); onDismiss() }) { Text("Retry") }
            } else {
                TextButton(onClick = onDismiss) { Text("Close") }
            }
        },
        dismissButton = {
            TextButton(onClick = onDismiss) { Text("Cancel") }
        },
    )
}

@Composable
private fun Detail(label: String, value: String, maxLines: Int = 1, onCopy: (() -> Unit)? = null) {
    Column(Modifier.fillMaxWidth()) {
        Text(label, style = MaterialTheme.typography.labelSmall, color = MaterialTheme.colorScheme.primary)
        if (onCopy != null) {
            Text(
                value,
                style = MaterialTheme.typography.bodySmall,
                maxLines = maxLines,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier
                    .fillMaxWidth()
                    .clickable(onClick = onCopy),
            )
        } else {
            Text(
                value,
                style = MaterialTheme.typography.bodySmall,
                maxLines = maxLines,
                overflow = TextOverflow.Ellipsis,
            )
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

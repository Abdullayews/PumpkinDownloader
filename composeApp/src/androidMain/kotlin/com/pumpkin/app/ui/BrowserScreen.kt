package com.pumpkin.app.ui

import android.annotation.SuppressLint
import android.graphics.Bitmap
import android.webkit.CookieManager
import android.webkit.WebResourceRequest
import android.webkit.WebResourceResponse
import android.webkit.WebView
import android.webkit.WebViewClient
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.filled.Refresh
import androidx.compose.material.icons.filled.VideoLibrary
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Badge
import androidx.compose.material3.BadgedBox
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import com.pumpkin.app.core.DownloadManager
import com.pumpkin.app.util.Links
import java.io.ByteArrayInputStream

/**
 * Built-in browser with a media sniffer and a small ad blocker; media links
 * found on a page are offered to the download dialog with page context.
 */
@SuppressLint("SetJavaScriptEnabled")
@Composable
fun BrowserScreen(modifier: Modifier, onDownload: (String) -> Unit) {
    var web by remember { mutableStateOf<WebView?>(null) }
    var address by remember { mutableStateOf("") }
    var current by remember { mutableStateOf("") }
    var showList by remember { mutableStateOf(false) }
    val sniffed = remember { mutableStateListOf<String>() }

    BackHandler(enabled = web?.canGoBack() == true) { web?.goBack() }

    fun go(raw: String) {
        val t = raw.trim()
        if (t.isEmpty()) return
        val url = when {
            t.startsWith("http://") || t.startsWith("https://") -> t
            !t.contains(' ') && t.contains('.') -> "https://$t"
            else -> "https://duckduckgo.com/?q=" + java.net.URLEncoder.encode(t, "UTF-8")
        }
        web?.loadUrl(url)
    }

    Column(modifier.fillMaxSize()) {
        Row(
            Modifier.fillMaxWidth().padding(horizontal = 6.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            IconButton({ web?.goBack() }) { Icon(Icons.AutoMirrored.Filled.ArrowBack, "Back") }
            OutlinedTextField(
                address, { address = it }, Modifier.weight(1f), singleLine = true,
                placeholder = { Text("Search or enter address") },
                keyboardOptions = KeyboardOptions(imeAction = ImeAction.Go),
                keyboardActions = KeyboardActions(onGo = { go(address) }),
            )
            IconButton({ web?.reload() }) { Icon(Icons.Default.Refresh, "Reload") }
            IconButton({ showList = true }) {
                BadgedBox(badge = { if (sniffed.isNotEmpty()) Badge { Text("${sniffed.size}") } }) {
                    Icon(Icons.Default.VideoLibrary, "Media")
                }
            }
        }
        AndroidView(
            modifier = Modifier.fillMaxSize(),
            factory = { ctx ->
                WebView(ctx).apply {
                    val cfg = DownloadManager.settings
                    settings.javaScriptEnabled = true
                    settings.domStorageEnabled = true
                    settings.mediaPlaybackRequiresUserGesture = true
                    if (cfg.browserDesktop) {
                        settings.userAgentString =
                            "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/124.0 Safari/537.36"
                    }
                    CookieManager.getInstance().setAcceptThirdPartyCookies(this, cfg.thirdPartyCookies)
                    webViewClient = object : WebViewClient() {
                        override fun onPageStarted(v: WebView, url: String, f: Bitmap?) {
                            current = url; address = url; sniffed.clear()
                        }

                        override fun shouldInterceptRequest(v: WebView, r: WebResourceRequest): WebResourceResponse? {
                            val u = r.url.toString()
                            if (DownloadManager.settings.adblock && Links.isAd(u)) {
                                return WebResourceResponse("text/plain", "utf-8", ByteArrayInputStream(ByteArray(0)))
                            }
                            if (Links.isMediaUrl(u) && u !in sniffed) {
                                v.post { if (u !in sniffed) sniffed.add(u) }
                            }
                            return null
                        }
                    }
                    setDownloadListener { url, _, _, _, _ -> onDownload(url) }
                    web = this
                    loadUrl("https://duckduckgo.com")
                }
            },
        )
    }

    if (showList) {
        AlertDialog(
            onDismissRequest = { showList = false },
            title = { Text("Media found on this page") },
            text = {
                if (sniffed.isEmpty()) {
                    Text("Nothing detected yet. Play the video, then reopen this list.")
                } else {
                    Column {
                        sniffed.forEach { u ->
                            Text(
                                u, maxLines = 2,
                                modifier = Modifier.fillMaxWidth().clickable {
                                    showList = false
                                    onDownload(u)
                                }.padding(vertical = 8.dp),
                            )
                        }
                    }
                }
            },
            confirmButton = {
                if (current.isNotBlank()) {
                    TextButton({ showList = false; onDownload(current) }) { Text("Use page URL") }
                }
            },
            dismissButton = { TextButton({ showList = false }) { Text("Close") } },
        )
    }
}

# Pumpkin

**A download manager built for mobile devices - simple, but fast.**

Pumpkin uses your device's full bandwidth: it splits downloads into up to 32 segments running at the same time, each segment writing directly into the file at its own offset. A 30-second download becomes 5 seconds. There is no merge step - the file is already in place while it downloads.

---

## What it gives you

|  |  |
|---|---|
| **Multi-part downloading** | Splits one file into up to 32 segments fetched in parallel; the server gives as much as it allows, Pumpkin takes it all |
| **Pause & resume** | Wi-Fi drops, battery dies - a half-finished download never vanishes; the app reopens with it marked `paused`, ready to continue |
| **Speed limit** | Don't want to saturate your network - set an MB/s cap and Pumpkin paces itself automatically |
| **Retry-After respect** | When the server says "429, wait a second", Pumpkin waits - no hammering, no getting blocked |
| **Integrity checks** | MD5 and SHA-256 are verified while the file is still downloading - a corrupted download never gets to your disk |
| **Link from clipboard** | Copy a link in the browser - the app offers it automatically when you open Pumpkin |
| **Persistent queue** | The queue lives in SQLite - reboot the device, your download list stays |
| **Built-in browser** | DuckDuckGo-powered search, media sniffer that lists every video/audio link on a page, and a small ad blocker |
| **Share & deep links** | Share a link from any app, open http(s)/media links, or use `pumpkin://add?url=` from a bookmarklet |
| **Keeps running** | A foreground service with a live progress notification (pause/resume all from the notification) keeps downloads alive when the app is closed |
| **Wi-Fi only mode** | Optional unmetered-network-only rule; queued items auto-resume when the network returns |
| **Mirrors & headers** | Alternate URLs per download tried in order on failure; custom request headers and a Netscape cookies.txt for login-gated content |
| **Integrity** | Expected MD5 / SHA-256 per item, verified while downloading |
| **Proxy & User-Agent** | HTTP/HTTPS/SOCKS5 proxy and a custom User-Agent for the whole app; TLS verification can be relaxed for self-signed servers |
| **Search & sort** | The queue searches by name, filters by status and sorts by size, age or name |
| **Light/dark/AMOLED theme** | Material You wallpaper colors (Android 12+) or one of 8 fixed accents; light / dark / AMOLED-black / system modes switch live, no restart |

## How it works

```
 Browser/clipboard          Pumpkin UI (Kotlin Multiplatform + Compose)
      |                                    |
      +---------- URL -------------->  Queue (SQLite)
                                           |
                                           v
                              Rust download engine (pumpkin-ffi)
                                 +---------+---------\
                              Part 1    Part 2  ... Part 32
                                 +----\----+----\----/
                                      v    v    v
                        each part writes to its own file offset
```

The UI is Kotlin Multiplatform - it ships as an Android APK today, with a desktop build prepared from the same shared code. The heavy lifting (segmentation, retries, hashing, speed pacing) happens in Rust on top of reqwest/tokio - fast and memory-safe.

## Install

1. Grab the APK from the releases page
2. Install it, paste a URL, hit **Download**
3. Done

## For servers (CLI)

The Rust core also ships as a command-line tool - useful on servers:

```bash
pumpkin add https://example.com/file.zip --parts 16
pumpkin import links.txt        # one URL per line, # comments supported
pumpkin extract "see this link http://..."   # pulls the URL out
```

## Project layout

```
core/               Rust workspace
+-- http/           segmented downloader (pause/resume/cancel, retries, hashing)
+-- engine/         queue + SQLite + event bus
+-- ffi/            JNI bridge (Android)
+-- cli/            command-line interface
shared/             Kotlin Multiplatform (common logic + JNI actuals)
composeApp/         Android APK (Compose Material 3)
    +-- ui/         Downloads / Browser / Settings screens, Add dialog, theme
    +-- core/       DownloadManager (queue orchestration), Settings store
    +-- service/    foreground DownloadService, notifications
    +-- util/       link extraction, ad/host lists, byte formatting
```

## License

GPL-3.0-or-later - [LICENSE](LICENSE). Third-party components: [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).

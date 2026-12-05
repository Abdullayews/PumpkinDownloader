# Third-Party Notices

Pumpkin incorporates the following third-party components.

## Rust core (`core/`)

| Component | License | Used for |
|---|---|---|
| tokio | MIT | async runtime, timers, channels |
| reqwest | MIT/Apache-2.0 | HTTP/HTTPS client (rustls) |
| rustls + ring | Apache-2.0/ISC/MIT | TLS backend |
| serde / serde_json | MIT | JSON serialization of events and rows |
| rusqlite (bundled SQLite) | MIT | queue persistence |
| md-5, sha2 (RustCrypto) | MIT/Apache-2.0 | integrity digests |
| uuid | MIT/Apache-2.0 | item identifiers |
| thiserror | MIT/Apache-2.0 | error types |
| clap | MIT/Apache-2.0 | CLI parsing |
| indicatif | MIT | CLI progress bars |
| jni crate | MIT/Apache-2.0 | JNI bridge |

## Kotlin Multiplatform (`shared/`, `composeApp/`)

| Component | License | Used for |
|---|---|---|
| Kotlin stdlib / coroutines | Apache-2.0 | shared logic |
| Compose Multiplatform / Material 3 | Apache-2.0 | UI |
| AndroidX Activity-Compose | Apache-2.0 | activity hosting |

Full license texts are distributed with each component's package. The project
itself is GPL-3.0-or-later (see LICENSE).

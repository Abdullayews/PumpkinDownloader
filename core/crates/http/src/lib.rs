//! pumpkin-http - segmented HTTP/HTTPS downloader for Pumpkin.
//!
//! Design:
//! - direct-to-offset segmented writes: every part writes into a preallocated
//!   file at its own offset, so there is NO merge step (GD3-style smart chunking);
//! - pause / resume / cancel through a `watch` control channel;
//! - unlimited retry with a custom delay (data already written is never lost:
//!   a part restarts from its current offset);
//! - per-download speed limit (simple pacing throttle);
//! - streaming MD5 / SHA-256 integrity verification while writing;
//! - resume support is detected (Accept-Ranges) and reported to the caller.

use std::collections::HashMap;
use std::io::SeekFrom;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use md5::Md5;
use md5::Digest as _;
use sha2::{Digest, Sha256};
use tokio::fs::File;
use tokio::io::{AsyncSeekExt, AsyncWriteExt};
use tokio::sync::{mpsc, watch};
use tokio::time::sleep;

/// Version reported in the default User-Agent header.
pub const USER_AGENT: &str = concat!("pumpkin/", env!("CARGO_PKG_VERSION"));

/// Install the rustls `ring` crypto provider once per process. Reqwest is
/// built with `rustls-no-provider`, so without this the first TLS request
/// (or even `Client::new()` in some builds) panics.
pub fn install_tls_provider() {
    let _ = rustls::crypto::ring::default_provider().install_default();
}

/// Upper bound on simultaneous parts per download (the spec's "up to 32").
pub const MAX_PARTS: u32 = 32;
/// Default number of segments for a multi-part download.
pub const DEFAULT_PARTS: u32 = 4;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("HTTP request failed: {0}")]
    Reqwest(#[from] reqwest::Error),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("HTTP status {0}")]
    Status(u16),
    #[error("server does not support byte ranges")]
    NoRangeSupport,
    #[error("hash mismatch ({algo}): expected {expected}, got {actual}")]
    HashMismatch {
        algo: &'static str,
        expected: String,
        actual: String,
    },
    #[error("download cancelled")]
    Cancelled,
    #[error("invalid configuration: {0}")]
    Invalid(String),
}

/// Runtime control of a download (pause / resume / cancel).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Control {
    Running,
    Paused,
    Cancelled,
}

impl Default for Control {
    fn default() -> Self {
        Control::Running
    }
}

/// One part's progress, exposed in `ProgressSnapshot`.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct PartProgress {
    pub index: u32,
    pub downloaded: u64,
    pub total: u64,
}

/// Lifecycle state of the download task, mirrored to the event bus.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "state", content = "data")]
pub enum TaskState {
    Running,
    Paused,
    Retrying { attempt: u32 },
    Completed,
    Failed { reason: String },
    Cancelled,
}

/// Snapshot pushed on the progress channel (throttled by the worker).
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct ProgressSnapshot {
    pub downloaded: u64,
    pub total: Option<u64>,
    pub speed_bps: u64,
    pub state: TaskState,
    pub parts: Vec<PartProgress>,
}

/// Everything the downloader needs for one item.
#[derive(Clone, Debug)]
pub struct DownloadOptions {
    pub url: String,
    pub out_path: PathBuf,
    /// 1..=32 segments. 1 = plain stream.
    pub parts: u32,
    /// 0 = unlimited retries; otherwise the cap per part.
    pub max_retries: u32,
    pub retry_delay: Duration,
    /// Extra backoff for 429/503 answers when the server sends `Retry-After`
    /// (seconds); the larger of retry_delay and Retry-After is used.
    pub honor_retry_after: bool,
    /// Global cap for THIS download, bytes/second.
    pub speed_limit_bps: Option<u64>,
    /// Per-part already-downloaded offsets, used to resume without data loss.
    /// `resume_offsets[i]` is the absolute file offset where part `i` must continue.
    pub resume_offsets: Option<Vec<u64>>,
    /// Extra request headers (auth, cookies, referrer...).
    pub headers: Vec<(String, String)>,
    /// Raw `Cookie:` header value (parsed from a Netscape jar by the caller);
    /// equivalent to `headers.push(("cookie",...))` but kept separate for
    /// future per-request cookie handling.
    pub cookie_header: Option<String>,
    /// Alternate URLs tried in order when the primary one keeps failing.
    pub mirrors: Vec<String>,
    pub expected_md5: Option<String>,
    pub expected_sha256: Option<String>,
}

impl Default for DownloadOptions {
    fn default() -> Self {
        Self {
            url: String::new(),
            out_path: PathBuf::new(),
            parts: DEFAULT_PARTS,
            max_retries: 0,
            retry_delay: Duration::from_secs(2),
            honor_retry_after: true,
            speed_limit_bps: None,
            resume_offsets: None,
            headers: Vec::new(),
            cookie_header: None,
            mirrors: Vec::new(),
            expected_md5: None,
            expected_sha256: None,
        }
    }
}

/// Result of a successful download.
#[derive(Clone, Debug)]
pub struct Outcome {
    pub final_path: PathBuf,
    pub bytes: u64,
    pub md5_hex: Option<String>,
    pub sha256_hex: Option<String>,
    pub elapsed: Duration,
    pub parts_used: u32,
}

/// What the server told us about the resource.
#[derive(Clone, Debug)]
struct Probe {
    size: Option<u64>,
    accepts_ranges: bool,
}

#[derive(Clone)]
struct Shared {
    client: reqwest::Client,
    opts: DownloadOptions,
}

/// Simple pacing throttle: if we exceed `limit * elapsed`, sleep the excess.
struct Throttle {
    limit: Option<u64>,
    start: Instant,
    sent: u64,
}

impl Throttle {
    fn new(limit: Option<u64>) -> Self {
        Self { limit, start: Instant::now(), sent: 0 }
    }
    async fn pace(&mut self, n: u64) {
        if let Some(limit) = self.limit {
            self.sent += n;
            let elapsed = self.start.elapsed().as_secs_f64();
            let allowed = limit as f64 * elapsed;
            let over = self.sent as f64 - allowed;
            if over > 0.0 {
                sleep(Duration::from_secs_f64(over / limit as f64)).await;
            }
        }
    }
}

/// Probe the resource: size and byte-range support.
/// HEAD first; if HEAD is refused or lacks a length, retry with `Range: bytes=0-0`
/// and a 206 answer (Content-Range carries the total size).
async fn probe(shared: &Shared) -> Result<Probe, Error> {
    let head = shared.client.head(&shared.opts.url).headers(header_map(&shared.opts.headers, shared.opts.cookie_header.as_deref())).send().await;
    if let Ok(resp) = &head {
        if resp.status().is_success() {
            let size = resp
.headers()
.get(reqwest::header::CONTENT_LENGTH)
.and_then(|v| v.to_str().ok())
.and_then(|v| v.parse::<u64>().ok());
            let ranges = resp
.headers()
.get("accept-ranges")
.and_then(|v| v.to_str().ok())
.map(|v| v.split(',').any(|t| t.trim() == "bytes"))
.unwrap_or(false);
            if size.is_some() {
                return Ok(Probe { size, accepts_ranges: ranges });
            }
        }
    }
    // HEAD failed or gave no length: try a 1-byte range GET.
    let resp = shared
.client
.get(&shared.opts.url)
.headers(header_map(&shared.opts.headers, shared.opts.cookie_header.as_deref()))
.header(reqwest::header::RANGE, "bytes=0-0")
.send()
.await?;
    let status = resp.status().as_u16();
    if status == 206 {
        // Content-Range: bytes 0-0/TOTAL
        let total = resp
.headers()
.get(reqwest::header::CONTENT_RANGE)
.and_then(|v| v.to_str().ok())
.and_then(|v| v.rsplit('/').next())
.and_then(|v| v.trim().parse::<u64>().ok());
        return Ok(Probe { size: total, accepts_ranges: true });
    }
    if resp.status().is_success() {
        // Server answered 200 to a range request: no range support (or HEAD lied).
        let size = resp
.headers()
.get(reqwest::header::CONTENT_LENGTH)
.and_then(|v| v.to_str().ok())
.and_then(|v| v.parse::<u64>().ok());
        return Ok(Probe { size, accepts_ranges: false });
    }
    Err(Error::Status(status))
}

fn header_map(pairs: &[(String, String)], cookie_header: Option<&str>) -> reqwest::header::HeaderMap {
    let mut map = reqwest::header::HeaderMap::new();
    map.insert(
        reqwest::header::USER_AGENT,
        reqwest::header::HeaderValue::from_static(USER_AGENT),
    );
    // Positional writes require an unsqueezed body: decompression would make
    // both offsets and Content-Length meaningless for a range download.
    map.insert(
        reqwest::header::ACCEPT_ENCODING,
        reqwest::header::HeaderValue::from_static("identity"),
    );
    if let Some(cookies) = cookie_header {
        if let Ok(value) = reqwest::header::HeaderValue::from_str(cookies) {
            map.insert(reqwest::header::COOKIE, value);
        }
    }
    for (k, v) in pairs {
        // Caller-provided headers always win over the defaults above.
        if let (Ok(name), Ok(value)) = (
            reqwest::header::HeaderName::from_bytes(k.as_bytes()),
            reqwest::header::HeaderValue::from_str(v),
        ) {
            map.insert(name, value);
        }
    }
    map
}

/// Run one download to completion (or control stop).
///
/// `control` must be a live receiver; `progress` receives throttled snapshots.
/// On cancel the partially written file stays on disk for a later resume.
pub async fn download(
    opts: DownloadOptions,
    mut control: watch::Receiver<Control>,
    progress: mpsc::Sender<ProgressSnapshot>,
    client: reqwest::Client,
) -> Result<Outcome, Error> {
    if opts.parts == 0 || opts.parts > MAX_PARTS {
        return Err(Error::Invalid(format!("parts must be 1..={MAX_PARTS}")));
    }
    if opts.parts > 1 {
        // Multi-part requires known size + range support; the probe decides.
    }
    let mut shared = Shared { client, opts };
    let probe_res = probe(&shared).await;
    // Mirror failover: probe failures on the primary URL fall through to each
    // mirror in order; the first one that answers wins.
    if probe_res.is_err() && !shared.opts.mirrors.is_empty() {
        for m in shared.opts.mirrors.clone() {
            let mut candidate = shared.clone();
            candidate.opts.url = m.clone();
            if probe(&candidate).await.is_ok() {
                shared = candidate; // carries the winning URL
                break;
            }
        }
    }
    let probe = probe(&shared).await?;
    let multipart = probe.accepts_ranges && probe.size.is_some() && shared.opts.parts > 1;
    let resume_offsets = shared.opts.resume_offsets.clone().unwrap_or_default();

    let mut f = File::options()
.read(true)
.write(true)
.create(true)
.open(&shared.opts.out_path)
.await?;
    if let Some(size) = probe.size {
        if f.metadata().await.map(|m| m.len()).unwrap_or(0) < size {
            f.set_len(size).await?; // preallocate; parts write into their offsets
        }
    }
    drop(f);

    let started = Instant::now();
    let total_dl = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
    let running = std::sync::Arc::new(std::sync::atomic::AtomicU32::new(shared.opts.parts.min(MAX_PARTS)));
    let hashes = std::sync::Arc::new(std::sync::Mutex::new(Hashers::needed(&shared.opts)));

    let mut handles = Vec::new();
    let parts_used = if multipart { shared.opts.parts } else { 1 };

    for i in 0..parts_used {
        let shared = shared.clone();
        let control = control.clone();
        let progress = progress.clone();
        let total_dl = total_dl.clone();
        let running = running.clone();
        let hashes = hashes.clone();
        let probe_size = probe.size;
        let offset = resume_offsets.get(i as usize).copied().unwrap_or(0);
        handles.push(tokio::spawn(async move {
            part_worker(shared, i, offset, probe_size, control, progress, total_dl, running, hashes).await
        }));
    }

    let mut results = Vec::new();
    for h in handles {
        results.push(h.await.map_err(|e| Error::Io(std::io::Error::other(e)))?);
    }
    let elapsed = started.elapsed();
    let bytes = total_dl.load(std::sync::atomic::Ordering::SeqCst);

    // Any part that stopped as Cancelled => whole download is cancelled.
    for r in &results {
        if matches!(r, PartResult::Cancelled) {
            let _ = progress
.send(ProgressSnapshot {
                    downloaded: bytes,
                    total: probe.size,
                    speed_bps: 0,
                    state: TaskState::Cancelled,
                    parts: Vec::new(),
                })
.await;
            return Err(Error::Cancelled);
        }
    }
    for r in &results {
        if let PartResult::Failed(reason) = r {
            let _ = progress
.send(ProgressSnapshot {
                    downloaded: bytes,
                    total: probe.size,
                    speed_bps: 0,
                    state: TaskState::Failed { reason: reason.clone() },
                    parts: Vec::new(),
                })
.await;
            return Err(Error::Status(0)).map_err(|_| Error::Invalid(reason.clone()));
        }
    }

    let (md5_hex, sha256_hex) = {
        let mut h = hashes.lock().unwrap();
        h.finish()
    };
    if let Some(expected) = &shared.opts.expected_md5 {
        if md5_hex.as_deref() != Some(expected.as_str()) {
            return Err(Error::HashMismatch {
                algo: "md5",
                expected: expected.clone(),
                actual: md5_hex.unwrap_or_default(),
            });
        }
    }
    if let Some(expected) = &shared.opts.expected_sha256 {
        if sha256_hex.as_deref() != Some(expected.as_str()) {
            return Err(Error::HashMismatch {
                algo: "sha256",
                expected: expected.clone(),
                actual: sha256_hex.unwrap_or_default(),
            });
        }
    }

    let _ = progress
.send(ProgressSnapshot {
            downloaded: bytes,
            total: probe.size,
            speed_bps: if elapsed.as_secs_f64() > 0.0 { (bytes as f64 / elapsed.as_secs_f64()) as u64 } else { bytes },
            state: TaskState::Completed,
            parts: Vec::new(),
        })
.await;

    Ok(Outcome {
        final_path: shared.opts.out_path.clone(),
        bytes,
        md5_hex,
        sha256_hex,
        elapsed,
        parts_used,
    })
}

enum PartResult {
    Done(u64),
    Cancelled,
    Failed(String),
}

struct Hashers {
    md5: Option<Md5>,
    sha256: Option<Sha256>,
}

impl Hashers {
    fn needed(opts: &DownloadOptions) -> Self {
        Self {
            md5: if opts.expected_md5.is_some() { Some(Md5::new()) } else { None },
            sha256: if opts.expected_sha256.is_some() { Some(Sha256::new()) } else { None },
        }
    }
    fn update(&mut self, chunk: &[u8]) {
        if let Some(h) = &mut self.md5 {
            <_ as Digest>::update(&mut *h, chunk);
        }
        if let Some(h) = &mut self.sha256 {
            Digest::update(h, chunk);
        }
    }
    fn finish(&mut self) -> (Option<String>, Option<String>) {
        let md5_hex = self.md5.as_mut().map(|h| {
            let out = Md5::clone(h).finalize();
            hex(&out)
        });
        let sha_hex = self.sha256.as_mut().map(|h| {
            let out = Sha256::clone(h).finalize();
            hex(&out)
        });
        (md5_hex, sha_hex)
    }
}

fn hex(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        s.push_str(&format!("{:02x}", b));
    }
    s
}

/// Worker for one part (or the single stream).
async fn part_worker(
    shared: Shared,
    index: u32,
    start_offset: u64,
    total_size: Option<u64>,
    mut control: watch::Receiver<Control>,
    progress: mpsc::Sender<ProgressSnapshot>,
    total_dl: std::sync::Arc<std::sync::atomic::AtomicU64>,
    running: std::sync::Arc<std::sync::atomic::AtomicU32>,
    hashes: std::sync::Arc<std::sync::Mutex<Hashers>>,
) -> PartResult {
    // Determine this part's absolute byte window.
    let (seg_start, seg_end) = match total_size {
        Some(size) if shared.opts.parts > 1 => {
            let base = size / shared.opts.parts as u64;
            let start = index as u64 * base;
            let end = if index == shared.opts.parts - 1 { size - 1 } else { start + base - 1 };
            (start, end)
        }
        _ => (0, u64::MAX), // single stream, unknown or unbounded
    };
    let part_total = if seg_end == u64::MAX { 0 } else { seg_end - seg_start + 1 };

    let mut offset = seg_start.max(start_offset);
    let mut attempt: u32 = 0;
    let mut last_emit = Instant::now() - Duration::from_secs(10);
    let mut window = std::sync::Mutex::new(Instant::now());
    let mut window_bytes: u64 = 0;
    let mut done = 0u64;
    let mut throttle = Throttle::new(shared.opts.speed_limit_bps);

    macro_rules! emit {
        ($state:expr) => {{
            let _ = progress
.send(ProgressSnapshot {
                    downloaded: total_dl.load(std::sync::atomic::Ordering::SeqCst),
                    total: total_size,
                    speed_bps: window_bytes,
                    state: $state,
                    parts: vec![PartProgress { index, downloaded: done, total: part_total }],
                })
.await;
        }};
    }

    let mut file = match File::options()
.read(true)
.write(true)
.open(&shared.opts.out_path)
.await
    {
        Ok(f) => f,
        Err(e) => return PartResult::Failed(e.to_string()),
    };

    loop {
        // Honor control state before every request.
        while *control.borrow_and_update() != Control::Running {
            if *control.borrow_and_update() == Control::Cancelled {
                running.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
                return PartResult::Cancelled;
            }
            emit!(TaskState::Paused);
            if control.changed().await.is_err() {
                return PartResult::Cancelled;
            }
        }

        if seg_end != u64::MAX && offset > seg_end {
            running.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
            return PartResult::Done(done);
        }

        let range = if seg_end == u64::MAX {
            format!("bytes={}-", offset)
        } else {
            format!("bytes={}-{}", offset, seg_end)
        };
        let resp = match shared
.client
.get(&shared.opts.url)
.headers(header_map(&shared.opts.headers, shared.opts.cookie_header.as_deref()))
.header(reqwest::header::RANGE, &range)
.timeout(Duration::from_secs(30))
.send()
.await
        {
            Ok(r) => r,
            Err(e) => {
                attempt += 1;
                if shared.opts.max_retries != 0 && attempt > shared.opts.max_retries {
                    running.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
                    return PartResult::Failed(e.to_string());
                }
                emit!(TaskState::Retrying { attempt });
                sleep(shared.opts.retry_delay).await;
                continue;
            }
        };
        let status = resp.status().as_u16();
        if !(status == 200 || status == 206 || status == 416) {
            // 429/503: the server asked us to back off - honor Retry-After when present.
            let delay = if shared.opts.honor_retry_after && (status == 429 || status == 503) {
                let ra = resp
.headers()
.get(reqwest::header::RETRY_AFTER)
.and_then(|v| v.to_str().ok())
.and_then(|v| v.parse::<u64>().ok())
.map(Duration::from_secs)
.unwrap_or(shared.opts.retry_delay);
                ra.max(shared.opts.retry_delay)
            } else {
                shared.opts.retry_delay
            };
            attempt += 1;
            if shared.opts.max_retries != 0 && attempt > shared.opts.max_retries {
                running.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
                return PartResult::Failed(format!("HTTP {}", status));
            }
            emit!(TaskState::Retrying { attempt });
            sleep(delay).await;
            continue;
        }
        if status == 416 {
            // Requested range already satisfied (or past EOF): treat as done.
            running.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
            return PartResult::Done(done);
        }
        if status == 200 && seg_start > 0 {
            // Server ignored the range: we cannot safely continue a mid-file part.
            running.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
            return PartResult::Failed("server ignored Range request".into());
        }

        let mut stream = Box::pin(resp.bytes_stream());
        let mut write_offset = offset;
        let mut keep = true;
        while let Some(chunk) = stream.next().await {
            // Cancellation can also arrive mid-stream.
            if *control.borrow_and_update() == Control::Cancelled {
                running.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
                return PartResult::Cancelled;
            }
            let chunk = match chunk {
                Ok(c) => c,
                Err(e) => {
                    attempt += 1;
                    if shared.opts.max_retries != 0 && attempt > shared.opts.max_retries {
                        running.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
                        return PartResult::Failed(e.to_string());
                    }
                    emit!(TaskState::Retrying { attempt });
                    sleep(shared.opts.retry_delay).await;
                    offset = write_offset; // resume from where we last wrote
                    keep = false;
                    break;
                }
            };
            if chunk.is_empty() {
                continue;
            }
            if let Err(e) = file.seek(SeekFrom::Start(write_offset)).await {
                return PartResult::Failed(e.to_string());
            }
            if let Err(e) = file.write_all(&chunk).await {
                return PartResult::Failed(e.to_string());
            }
            hashes.lock().unwrap().update(&chunk);
            write_offset += chunk.len() as u64;
            done += chunk.len() as u64;
            window_bytes += chunk.len() as u64;
            total_dl.fetch_add(chunk.len() as u64, std::sync::atomic::Ordering::SeqCst);
            throttle.pace(chunk.len() as u64).await;
            if last_emit.elapsed() >= Duration::from_millis(250) {
                last_emit = Instant::now();
                {
                    let mut w = window.lock().unwrap();
                    if w.elapsed() >= Duration::from_secs(1) {
                        *w = Instant::now();
                        window_bytes = 0;
                    }
                }
                emit!(TaskState::Running);
            }
        }
        if !keep {
            continue;
        }
        offset = write_offset;
        if seg_end == u64::MAX {
            // Unknown-size single stream: EOF reached.
            running.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
            return PartResult::Done(done);
        }
        if offset > seg_end {
            running.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
            return PartResult::Done(done);
        }
        // Server closed mid-part (short read): loop again from current offset.
        attempt += 1;
        if shared.opts.max_retries != 0 && attempt > shared.opts.max_retries {
            running.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
            return PartResult::Failed("connection closed before part end".into());
        }
        emit!(TaskState::Retrying { attempt });
        sleep(shared.opts.retry_delay).await;
    }
}

/// Convenience: probe only (used by the engine to show resume support).
pub async fn probe_url(url: &str, client: &reqwest::Client) -> Result<ProbeInfo, Error> {
    let shared = Shared {
        client: client.clone(),
        opts: DownloadOptions {
            url: url.to_string(),
..Default::default()
        },
    };
    let p = probe(&shared).await?;
    Ok(ProbeInfo { size: p.size, accepts_ranges: p.accepts_ranges })
}

/// Public probe result.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct ProbeInfo {
    pub size: Option<u64>,
    pub accepts_ranges: bool,
}

pub type Headers = HashMap<String, String>;

/// Extract the first plausible http(s) URL from arbitrary text (clipboard,
/// share sheet,.txt import). Returns `None` if no URL is found.
///
/// Recognizes a bare `http://` / `https://` prefix even inside surrounding
/// prose, plus `www.`-prefixed hosts without a scheme.
pub fn extract_url(text: &str) -> Option<String> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    // Exact one-liner: the caller already trimmed to just a URL.
    if looks_like_url(text) {
        return Some(normalize_scheme(text));
    }
    // Otherwise scan tokens for the first URL-looking one.
    for tok in text.split_whitespace() {
        let tok = tok.trim_matches(|c: char| c == '(' || c == ')' || c == '<' || c == '>' || c == '"' || c == ',');
        if looks_like_url(tok) {
            return Some(normalize_scheme(tok));
        }
    }
    // Last resort: a URL embedded mid-line without spaces.
    let mut best: Option<&str> = None;
    for marker in ["http://", "https://"] {
        if let Some(pos) = text.find(marker) {
            let rest = &text[pos..];
            let end = rest.find(|c: char| c.is_whitespace()).unwrap_or(rest.len());
            let cand = &rest[..end];
            if looks_like_url(cand) {
                if best.map_or(true, |b| b.len() < cand.len()) {
                    best = Some(cand);
                }
            }
        }
    }
    best.map(|c| normalize_scheme(c))
}

fn looks_like_url(s: &str) -> bool {
    (s.starts_with("http://") || s.starts_with("https://") || s.starts_with("www."))
        && s.len() > "https://".len()
        && s.contains('.')
        && !s.contains(char::is_whitespace)
}

fn normalize_scheme(s: &str) -> String {
    if s.starts_with("www.") {
        format!("https://{s}")
    } else {
        s.to_string()
    }
}

#[cfg(test)]
mod url_tests {
    use super::{extract_url, USER_AGENT};

    #[test]
    fn bare_url() {
        assert_eq!(extract_url("https://example.com/file.zip"), Some("https://example.com/file.zip".into()));
    }

    #[test]
    fn url_in_prose() {
        assert_eq!(
            extract_url("check this link http://cdn.example.org/a/b.bin thanks"),
            Some("http://cdn.example.org/a/b.bin".into())
        );
    }

    #[test]
    fn www_without_scheme() {
        assert_eq!(extract_url("www.example.com/x"), Some("https://www.example.com/x".into()));
    }

    #[test]
    fn no_url() {
        assert_eq!(extract_url("plain text without links"), None);
        assert_eq!(extract_url(""), None);
    }

    #[test]
    fn multiple_takes_first() {
        assert_eq!(
            extract_url("http://a.com/1 https://b.org/2"),
            Some("http://a.com/1".into())
        );
    }

    #[test]
    fn user_agent_is_stable() {
        assert!(USER_AGENT.starts_with("pumpkin/"));
    }
}

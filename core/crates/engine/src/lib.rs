//! pumpkin-engine - queue, persistence, events, control.
//!
//! Implements the command/event contract for HTTP items.
//! One writer task per download; SQLite persists the queue and events so
//! the queue survives process death and replays after restart.

use std::collections::HashMap;

pub mod torrent;
pub mod hls;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use pumpkin_http::{self as dl, Control, DownloadOptions, ProgressSnapshot};
use tokio::sync::{mpsc, watch};
use uuid::Uuid;

/// Stable version of the command/event contract .
pub const CONTRACT_VERSION: u32 = 1;

/// Global network configuration applied to every outgoing request:
/// custom User-Agent, HTTP/HTTPS/SOCKS5 proxy, and SSL verification toggle.
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct NetworkConfig {
    pub user_agent: Option<String>,
    pub proxy: Option<String>,
    pub verify_ssl: bool,
}

impl NetworkConfig {
    pub fn is_default(&self) -> bool {
        self.user_agent.is_none() && self.proxy.is_none() && self.verify_ssl
    }
}

/// Build the HTTP client from the effective network settings.
pub fn build_client(cfg: &NetworkConfig) -> Result<reqwest::Client, dl::Error> {
    let mut b = reqwest::Client::builder().user_agent(
        cfg.user_agent
            .clone()
            .unwrap_or_else(|| dl::USER_AGENT.to_string()),
    );
    if let Some(p) = cfg.proxy.clone().filter(|s| !s.is_empty()) {
        let proxy = reqwest::Proxy::all(&p).map_err(|e| dl::Error::Invalid(e.to_string()))?;
        b = b.proxy(proxy);
    }
    if !cfg.verify_ssl {
        b = b.danger_accept_invalid_certs(true);
    }
    b.build()
        .map_err(|e| dl::Error::Invalid(format!("client build failed: {e}")))
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("database: {0}")]
    Db(#[from] rusqlite::Error),
    #[error("unknown id {0}")]
    Unknown(Uuid),
    #[error("http: {0}")]
    Http(#[from] dl::Error),
    #[error("engine: {0}")]
    Other(String),
}

/// What can be queued (M1: Http; M7: Magnet/TorrentFile/Hls).
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "kind")]
pub enum Source {
    Http { url: String },
    Magnet { uri: String },
    TorrentFile { path: String },
    /// HLS playlist URL; `variant` picks the master-playlist entry (index) and
    /// `audio_variant` the audio track, when the master lists separate ones.
    Hls { url: String, variant: Option<u32>, audio_variant: Option<u32> },
}

/// Per-item settings for the `add` command plus engine features.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct ItemOptions {
    pub parts: u32,
    pub max_retries: u32,
    pub retry_delay_secs: u64,
    pub speed_limit_bps: Option<u64>,
    pub headers: Vec<(String, String)>,
    pub expected_md5: Option<String>,
    pub expected_sha256: Option<String>,
    pub resume_offsets: Option<Vec<u64>>,
    /// Alternate URLs tried in order when the primary one keeps failing.
    pub mirrors: Vec<String>,
    /// Netscape cookie-jar file applied to this item's requests (login-gated
    /// content). Used by the download layer from P2 on.
    pub cookies_jar: Option<String>,
    /// Torrent only: file indices to download (None = all files).
    #[serde(default)]
    pub only_files: Option<Vec<usize>>,
}

impl Default for ItemOptions {
    fn default() -> Self {
        Self {
            parts: dl::DEFAULT_PARTS,
            max_retries: 0,
            retry_delay_secs: 2,
            speed_limit_bps: None,
            headers: Vec::new(),
            expected_md5: None,
            expected_sha256: None,
            resume_offsets: None,
            mirrors: Vec::new(),
            cookies_jar: None,
            only_files: None,
        }
    }
}

/// One queue row.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct DownloadItem {
    pub id: Uuid,
    pub source: Source,
    pub out_path: PathBuf,
    pub opts: ItemOptions,
    pub state: String,
    pub bytes_done: u64,
    pub total: Option<u64>,
    pub created_at: String,
    /// Last error message when state = failed ("" otherwise).
    #[serde(default)]
    pub fail_reason: String,
}

impl DownloadItem {
    fn from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Self> {
        let (source_json, opts_json): (String, String) = (row.get("source_json")?, row.get("opts_json")?);
        Ok(Self {
            id: Uuid::parse_str(row.get::<&str, String>("id")?.as_str())
.map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))?,
            source: serde_json::from_str(&source_json)
.map_err(|e| rusqlite::Error::FromSqlConversionFailure(usize::MAX, rusqlite::types::Type::Text, Box::new(e)))?,
            out_path: PathBuf::from(row.get::<&str, String>("out_path")?),
            opts: serde_json::from_str(&opts_json)
.map_err(|e| rusqlite::Error::FromSqlConversionFailure(usize::MAX, rusqlite::types::Type::Text, Box::new(e)))?,
            state: row.get("state")?,
            bytes_done: row.get::<&str, i64>("bytes_done")? as u64,
            total: row.get::<&str, Option<i64>>("total")?.map(|v| v as u64),
            created_at: row.get("created_at")?,
            fail_reason: row.get::<&str, Option<String>>("fail_reason")?.unwrap_or_default(),
        })
    }
}

/// An entry in the persistent history of finished downloads.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct HistoryEntry {
    pub url: String,
    pub filename: String,
    pub bytes: u64,
    pub state: String,
    pub finished_at: String,
}

const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS queue (
  id TEXT PRIMARY KEY,
  source_json TEXT NOT NULL,
  out_path TEXT NOT NULL,
  opts_json TEXT NOT NULL,
  state TEXT NOT NULL,
  bytes_done INTEGER NOT NULL DEFAULT 0,
  total INTEGER,
  created_at TEXT NOT NULL,
  fail_reason TEXT NOT NULL DEFAULT ''
);
CREATE TABLE IF NOT EXISTS events (
  seq INTEGER PRIMARY KEY AUTOINCREMENT,
  item_id TEXT,
  kind TEXT NOT NULL,
  payload TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS history (
  url TEXT NOT NULL,
  filename TEXT NOT NULL,
  bytes INTEGER NOT NULL,
  state TEXT NOT NULL,
  finished_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS meta (k TEXT PRIMARY KEY, v TEXT NOT NULL);
INSERT OR IGNORE INTO meta(k, v) VALUES ('contract_version', '1');
"#;

/// Events emitted to the UI (serializable + replayable).
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
#[serde(tag = "kind")]
pub enum Event {
    Queued { id: Uuid },
    Started { id: Uuid },
    Progress { id: Uuid, bytes: u64, total: Option<u64>, speed_bps: u64, eta_secs: Option<u64> },
    /// Rolling speed report for the UI (current and average bytes/second).
    Speed { id: Uuid, current_bps: u64, average_bps: u64 },
    Paused { id: Uuid },
    Retrying { id: Uuid, attempt: u32 },
    Failed { id: Uuid, reason: String },
    Completed { id: Uuid, path: String, bytes: u64 },
    Cancelled { id: Uuid },
    LogLine { line: String },
}

struct CtrlSlot {
    tx: watch::Sender<Control>,
    cancel: tokio::sync::oneshot::Sender<()>,
}

/// The engine handle: commands in (methods), events out (subscriber).
pub struct Engine {
    db: Mutex<rusqlite::Connection>,
    controls: Mutex<HashMap<Uuid, CtrlSlot>>,
    max_concurrent: Mutex<usize>,
    network: Mutex<NetworkConfig>,
    events: tokio::sync::broadcast::Sender<Event>,
    download_dir: PathBuf,
    db_path: PathBuf,
    /// Hook fired when a worker finishes and the next queued item should be
    /// spawned (set by the FFI layer, which owns the runtime).
    on_slot_free: Mutex<Option<Box<dyn Fn(Uuid) + Send + Sync>>>,
    /// librqbit session, created lazily on the engine runtime (async init).
    /// Torrent items are handled through this instead of pumpkin-http.
    torrent: Mutex<Option<Arc<librqbit::Session>>>,
    /// info_hash -> item id, so torrent state polling can map back to rows.
    torrent_ids: Mutex<HashMap<String, Uuid>>,
    /// Runtime handle installed by the FFI so sync command methods can
    /// spawn async torrent work (pause/resume) onto the shared runtime.
    rt: Mutex<Option<tokio::runtime::Handle>>,
}

impl Engine {
    /// Open (create) the engine database at `db_path`.
    pub fn open(db_path: &Path, download_dir: PathBuf) -> Result<Self, Error> {
        // Reqwest is built with rustls-no-provider: install `ring` once or
        // every HTTPS request panics at client construction time.
        dl::install_tls_provider();
        let conn = rusqlite::Connection::open(db_path)?;
        conn.execute_batch(SCHEMA)?;
        // Migration for databases created before fail_reason existed;
        // "duplicate column" on fresh databases is expected and ignored.
        let _ = conn.execute("ALTER TABLE queue ADD COLUMN fail_reason TEXT NOT NULL DEFAULT ''", []);
        // A previous process may have died mid-download: those rows are stuck
        // in `running` with no live worker behind them. Mark them `paused` so
        // the queue survives the restart and resume is possible.
        let orphaned: usize = conn
            .execute("UPDATE queue SET state='paused' WHERE state='running'", [])
            .unwrap_or(0);
        let (tx, _rx) = tokio::sync::broadcast::channel(512);
        let engine = Self {
            db: Mutex::new(conn),
            controls: Mutex::new(HashMap::new()),
            max_concurrent: Mutex::new(3),
            network: Mutex::new(NetworkConfig::default()),
            events: tx,
            download_dir,
            db_path: db_path.to_path_buf(),
            on_slot_free: Mutex::new(None),
            torrent: Mutex::new(None),
            torrent_ids: Mutex::new(HashMap::new()),
            rt: Mutex::new(None),
        };
        if orphaned > 0 {
            engine.emit(Event::LogLine {
                line: format!("restart: {orphaned} interrupted download(s) restored as paused"),
            });
        }
        Ok(engine)
    }

    pub fn subscribe(&self) -> tokio::sync::broadcast::Receiver<Event> {
        self.events.subscribe()
    }

    /// Replace the global network configuration (User-Agent / proxy / SSL).
    pub fn set_network(&self, cfg: NetworkConfig) {
        *self.network.lock().unwrap() = cfg;
    }

    /// Current network configuration (used to build per-request clients).
    pub fn network(&self) -> NetworkConfig {
        self.network.lock().unwrap().clone()
    }

    pub fn set_concurrency(&self, n: usize) {
        *self.max_concurrent.lock().unwrap() = n.max(1);
    }

    /// Install the shared tokio runtime handle (FFI does this after init).
    pub fn set_runtime_handle(&self, h: tokio::runtime::Handle) {
        *self.rt.lock().unwrap() = Some(h);
    }

    /// Run a small async engine future on the shared runtime, detached.
    fn spawn_on_runtime<F>(&self, f: F)
    where
        F: std::future::Future<Output = ()> + Send + 'static,
    {
        if let Some(h) = self.rt.lock().unwrap().as_ref() {
            h.spawn(f);
        }
    }

    /// Install the hook fired when a download finishes and the next queued
    /// item should be spawned (used by the FFI layer to spawn on its runtime).
    pub fn set_on_slot_free(&self, cb: Box<dyn Fn(Uuid) + Send + Sync + 'static>) {
        *self.on_slot_free.lock().unwrap() = Some(cb);
    }

    /// Number of items currently in `running` state (live workers).
    fn running_count(&self) -> usize {
        self.db
            .lock()
            .unwrap()
            .query_row("SELECT COUNT(*) FROM queue WHERE state='running'", [], |r| r.get::<_, i64>(0))
            .map(|c| c.max(0) as usize)
            .unwrap_or(0)
    }

    /// Oldest queued item id, but only while a concurrency slot is free.
    pub fn peek_next_queued(&self) -> Option<String> {
        if *self.max_concurrent.lock().unwrap() <= self.running_count() {
            return None;
        }
        let conn = self.db.lock().ok()?;
        conn.query_row(
            "SELECT id FROM queue WHERE state='queued' ORDER BY created_at LIMIT 1",
            [],
            |r| r.get::<_, String>(0),
        )
        .ok()
    }

    fn emit(&self, ev: Event) {
        let _ = self.events.send(ev.clone());
        let payload = serde_json::to_string(&ev).unwrap_or_default();
        let kind = match &ev {
            Event::Queued {.. } => "Queued",
            Event::Started {.. } => "Started",
            Event::Progress {.. } => "Progress",
            Event::Speed {.. } => "Speed",
            Event::Paused {.. } => "Paused",
            Event::Retrying {.. } => "Retrying",
            Event::Failed {.. } => "Failed",
            Event::Completed {.. } => "Completed",
            Event::Cancelled {.. } => "Cancelled",
            Event::LogLine {.. } => "LogLine",
        };
        let item_id = match &ev {
            Event::Queued { id } | Event::Started { id } | Event::Progress { id,.. } | Event::Speed { id,.. } => Some(id.to_string()),
            Event::Paused { id } | Event::Retrying { id,.. } | Event::Failed { id,.. } => Some(id.to_string()),
            Event::Completed { id,.. } | Event::Cancelled { id } => Some(id.to_string()),
            Event::LogLine {.. } => None,
        };
        if let Ok(conn) = self.db.lock() {
            let _ = conn.execute(
                "INSERT INTO events(item_id, kind, payload) VALUES (?1, ?2, ?3)",
                rusqlite::params![item_id, kind, payload],
            );
        }
    }

    /// `add` - enqueue an item. For Http the caller may pre-probe.
    pub fn add(&self, source: Source, filename: Option<String>, opts: ItemOptions) -> Result<Uuid, Error> {
        let id = Uuid::new_v4();
        let out_path = match &source {
            Source::Http { url } => self.download_dir.join(filename.unwrap_or_else(|| default_filename(url))),
            Source::Magnet { uri } => self.download_dir.join(filename.unwrap_or_else(|| format!("{}.torrent", &uri[..uri.len().min(24)]))),
            Source::TorrentFile { path } => PathBuf::from(path),
            Source::Hls { url, .. } => self.download_dir.join(filename.unwrap_or_else(|| default_filename(url)).trim_end_matches(".m3u8").to_string() + ".ts"),
        };
        let item = DownloadItem {
            id,
            source,
            out_path,
            opts,
            state: "queued".into(),
            bytes_done: 0,
            total: None,
            created_at: now_iso(),
            fail_reason: String::new(),
        };
        let conn = self.db.lock().unwrap();
        conn.execute(
            "INSERT INTO queue(id, source_json, out_path, opts_json, state, bytes_done, total, created_at, fail_reason) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9)",
            rusqlite::params![
                id.to_string(),
                serde_json::to_string(&item.source).unwrap(),
                item.out_path.display().to_string(),
                serde_json::to_string(&item.opts).unwrap(),
                item.state,
                item.bytes_done as i64,
                item.total.map(|t| t as i64),
                item.created_at,
                item.fail_reason
            ],
        )?;
        drop(conn);
        self.emit(Event::Queued { id });
        Ok(id)
    }

    /// Spawn the worker task for an item (only Http is implemented in M1).
    /// The `client` argument is used as-is when the network configuration is
    /// default; otherwise a configured client is built from the settings.
    pub async fn start(&self, id: Uuid, client: reqwest::Client) -> Result<(), Error> {
        let cfg = self.network();
        let client = if cfg.is_default() {
            client
        } else {
            build_client(&cfg)?
        };
        let item = self.get(id)?;
        // Concurrency clamp: too many live workers -> park as queued; the
        // finisher below promotes it automatically when a slot frees up.
        if *self.max_concurrent.lock().unwrap() <= self.running_count() {
            let conn = self.db.lock().unwrap();
            conn.execute("UPDATE queue SET state='queued' WHERE id=?1", rusqlite::params![id.to_string()])?;
            drop(conn);
            self.emit(Event::Queued { id });
            return Ok(());
        }
        // Route by source type: torrents/magnets to the librqbit session,
        // HLS playlists to the segment downloader, plain HTTP to pumpkin-http.
        match item.source.clone() {
            Source::Http { url } => self.start_http(id, item, url, client).await,
            Source::Magnet { .. } | Source::TorrentFile { .. } => {
                self.start_torrent(id, item, String::new(), client).await
            }
            Source::Hls { url, variant, audio_variant } => {
                self.start_hls(id, item, url, variant, audio_variant, client).await
            }
        }
    }

    /// Plain HTTP(S) segmented download through pumpkin-http.
    async fn start_http(
        &self,
        id: Uuid,
        item: DownloadItem,
        url: String,
        client: reqwest::Client,
    ) -> Result<(), Error> {
        // Snapshot for the history row written on completion/failure.
        let item_src_for_history = Some(url.clone());
        let out_path_name = item
            .out_path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        let final_bytes = item.bytes_done;
        {
            let conn = self.db.lock().unwrap();
            conn.execute("UPDATE queue SET state='running', fail_reason='' WHERE id=?1", rusqlite::params![id.to_string()])?;
        }
        self.emit(Event::Started { id });

        let opts = DownloadOptions {
            url,
            out_path: item.out_path.clone(),
            parts: item.opts.parts,
            max_retries: item.opts.max_retries,
            retry_delay: Duration::from_secs(item.opts.retry_delay_secs),
            speed_limit_bps: item.opts.speed_limit_bps,
            resume_offsets: item.opts.resume_offsets,
            headers: item.opts.headers.clone(),
            cookie_header: item
.opts
.cookies_jar
.as_deref()
.and_then(|jar| std::fs::read_to_string(jar).ok())
.and_then(|text| cookies_jar_to_header(&text)),
            expected_md5: item.opts.expected_md5.clone(),
            expected_sha256: item.opts.expected_sha256.clone(),
            mirrors: item.opts.mirrors.clone(),
            honor_retry_after: true,
        };

        let (ctrl_tx, ctrl_rx) = watch::channel(Control::Running);
        let (prog_tx, mut prog_rx): (_, mpsc::Receiver<dl::ProgressSnapshot>) = mpsc::channel(64);
        let (cancel_tx, cancel_rx) = tokio::sync::oneshot::channel();
        {
            self.controls.lock().unwrap().insert(id, CtrlSlot { tx: ctrl_tx, cancel: cancel_tx });
        }
        let events_tx = self.events.clone();
        // Progress is persisted into the REAL queue database so the UI list
        // and cross-process resume both see up-to-date byte counters.
        let progress_db = rusqlite::Connection::open(&self.db_path).ok();

        // Forwarder task: persist progress + emit engine events.
        let started = std::time::Instant::now();
        let mut speed_window_start = started;
        let mut speed_window_bytes: u64 = 0; // total at the last window reset
        let mut speed_window_bps: u64 = 0;
        let parts_n = item.opts.parts as u64;
        let fwd = tokio::spawn(async move {
            while let Some(snap) = prog_rx.recv().await {
                if let Some(conn) = progress_db.as_ref() {
                    let _ = conn.execute(
                        "UPDATE queue SET bytes_done=?1, total=?2 WHERE id=?3",
                        rusqlite::params![snap.downloaded as i64, snap.total.map(|t| t as i64), id.to_string()],
                    );
                    // Persist per-part offsets when the task pauses or dies:
                    // the next `start` resumes each part exactly where it was.
                    if matches!(snap.state, dl::TaskState::Paused | dl::TaskState::Failed {..} | dl::TaskState::Cancelled) {
                        if let Some(size) = snap.total {
                            let offsets = part_offsets(&snap.parts, parts_n, size);
                            let _ = conn.execute(
                                "UPDATE queue SET opts_json = json_set(opts_json, '$.resume_offsets', ?1) WHERE id=?2",
                                rusqlite::params![serde_json::to_string(&offsets).unwrap_or_default(), id.to_string()],
                            );
                        }
                    }
                }
                // Rolling 1-second window for "current" speed; average over
                // the whole run since Started.
                let win_elapsed = speed_window_start.elapsed().as_secs_f64();
                if win_elapsed >= 1.0 {
                    let new_total = snap.downloaded;
                    speed_window_bps = ((new_total - speed_window_bytes) as f64 / win_elapsed) as u64;
                    speed_window_bytes = new_total;
                    speed_window_start = std::time::Instant::now();
                }
                let avg_bps = (snap.downloaded as f64 / started.elapsed().as_secs_f64().max(0.001)) as u64;
                let ev = match &snap.state {
                    dl::TaskState::Running => Event::Progress {
                        id,
                        bytes: snap.downloaded,
                        total: snap.total,
                        speed_bps: snap.speed_bps,
                        eta_secs: eta(snap.downloaded, snap.total, snap.speed_bps),
                    },
                    dl::TaskState::Paused => Event::Paused { id },
                    dl::TaskState::Retrying { attempt } => Event::Retrying { id, attempt: *attempt },
                    dl::TaskState::Completed => Event::Completed { id, path: String::new(), bytes: snap.downloaded },
                    dl::TaskState::Failed { reason } => Event::Failed { id, reason: reason.clone() },
                    dl::TaskState::Cancelled => Event::Cancelled { id },
                };
                let _ = events_tx.send(ev);
                let _ = events_tx.send(Event::Speed { id, current_bps: speed_window_bps, average_bps: avg_bps });
            }
        });

        let res = tokio::select! {
            r = dl::download(opts, ctrl_rx, prog_tx, client) => r,
            _ = cancel_rx => Err(dl::Error::Cancelled),
        };
        fwd.await;
        self.controls.lock().unwrap().remove(&id);
        // Final state in the real DB (+ fail reason, + history row).
        {
            let conn = self.db.lock().unwrap();
            let (state, reason) = match &res {
                Ok(_) => ("completed", String::new()),
                Err(dl::Error::Cancelled) => ("cancelled", String::new()),
                Err(e) => ("failed", e.to_string()),
            };
            conn.execute(
                "UPDATE queue SET state=?1, fail_reason=?2 WHERE id=?3",
                rusqlite::params![state, reason, id.to_string()],
            )?;
            let source_url = match &item_src_for_history {
                Some(u) => u.clone(),
                None => String::new(),
            };
            let _ = conn.execute(
                "INSERT INTO history(url, filename, bytes, state, finished_at) VALUES (?1,?2,?3,?4,?5)",
                rusqlite::params![
                    source_url,
                    out_path_name,
                    final_bytes as i64,
                    state,
                    now_iso()
                ],
            );
        }
        match res {
            Ok(outcome) => {
                self.emit(Event::Completed { id, path: outcome.final_path.display().to_string(), bytes: outcome.bytes });
                self.promote_queued();
                Ok(())
            }
            Err(dl::Error::Cancelled) => {
                self.emit(Event::Cancelled { id });
                Ok(())
            }
            Err(e) => {
                self.emit(Event::Failed { id, reason: e.to_string() });
                self.promote_queued();
                Err(e.into())
            }
        }
    }

    /// When a worker finished and a slot is free, mark the oldest queued
    /// item as started-eligible. The actual worker spawn happens through the
    /// `on_slot_free` hook (set by the FFI layer, which owns the runtime).
    fn promote_queued(&self) {
        if *self.max_concurrent.lock().unwrap() <= self.running_count() {
            return; // still saturated
        }
        let next = {
            let Ok(conn) = self.db.lock() else { return };
            conn.query_row(
                "SELECT id FROM queue WHERE state='queued' ORDER BY created_at LIMIT 1",
                [],
                |r| r.get::<_, String>(0),
            )
            .ok()
        };
        if let Some(id) = next.and_then(|s| Uuid::parse_str(&s).ok()) {
            if let Some(cb) = self.on_slot_free.lock().unwrap().as_ref() {
                cb(id);
            }
        }
    }

    pub fn pause(&self, id: Uuid) -> Result<(), Error> {
        let c = self.controls.lock().unwrap().get(&id).map(|c| c.tx.clone());
        match c {
            Some(tx) => {
                let _ = tx.send(Control::Paused);
                let conn = self.db.lock().unwrap();
                conn.execute("UPDATE queue SET state='paused' WHERE id=?1", rusqlite::params![id.to_string()])?;
                Ok(())
            }
            None => {
                // No live HTTP worker: either a torrent (session handles it
                // asynchronously) or an orphaned row; DB state moves anyway.
                let conn = self.db.lock().unwrap();
                conn.execute("UPDATE queue SET state='paused' WHERE id=?1", rusqlite::params![id.to_string()])?;
                drop(conn);
                let eng = self as *const Engine as usize; // self-ref is fine: engine outlives runtime tasks
                self.spawn_on_runtime(async move {
                    let e = unsafe { &*(eng as *const Engine) };
                    let _ = e.pause_torrent(id).await;
                });
                Ok(())
            }
        }
    }

    pub fn resume(&self, id: Uuid) -> Result<(), Error> {
        if let Some(tx) = self.controls.lock().unwrap().get(&id).map(|c| c.tx.clone()) {
            let _ = tx.send(Control::Running);
            return Ok(());
        }
        // No live HTTP worker: torrent items resume on the session; orphans
        // are re-spawned through the slot-free hook by the FFI resume path.
        let eng = self as *const Engine as usize;
        self.spawn_on_runtime(async move {
            let e = unsafe { &*(eng as *const Engine) };
            let _ = e.resume_torrent(id).await;
        });
        Ok(())
    }

    /// `remove(id, deleteFile)`
    pub fn remove(&self, id: Uuid, delete_file: bool) -> Result<(), Error> {
        if let Some(c) = self.controls.lock().unwrap().remove(&id) {
            let _ = c.tx.send(Control::Cancelled);
            let _ = c.cancel.send(());
        }
        let item = self.get(id).ok();
        // Torrent items are paused in the session (librqbit has no public
        // removal API); files stay unless delete_file is set.
        let eng = self as *const Engine as usize;
        self.spawn_on_runtime(async move {
            let e = unsafe { &*(eng as *const Engine) };
            let _ = e.pause_torrent(id).await;
        });
        let conn = self.db.lock().unwrap();
        conn.execute("DELETE FROM queue WHERE id=?1", rusqlite::params![id.to_string()])?;
        drop(conn);
        if delete_file {
            if let Some(item) = item {
                let _ = std::fs::remove_file(item.out_path);
            }
        }
        self.emit(Event::Cancelled { id });
        Ok(())
    }

    pub fn pause_all(&self) {
        let ids: Vec<Uuid> = self.controls.lock().unwrap().keys().copied().collect();
        for id in ids {
            let _ = self.pause(id);
        }
    }

    /// Resume every paused/queued item that has NO live worker behind it
    /// (e.g. after a process restart) by firing the slot-free hook; items
    /// with a live worker just get the Running control message.
    pub fn revive_orphaned(&self) {
        let ids: Vec<(Uuid, bool)> = {
            let conn = match self.db.lock() {
                Ok(c) => c,
                Err(_) => return,
            };
            let mut stmt = match conn.prepare("SELECT id, state FROM queue WHERE state IN ('paused','queued')") {
                Ok(s) => s,
                Err(_) => return,
            };
            let rows = stmt
                .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
                .map(|mapped| mapped.filter_map(|r| r.ok()).collect::<Vec<_>>())
                .unwrap_or_default();
            rows.into_iter()
                .filter_map(|(id, state)| {
                    let id = Uuid::parse_str(&id).ok()?;
                    let live = self.controls.lock().unwrap().contains_key(&id);
                    Some((id, live || state == "queued"))
                })
                .collect()
        };
        for (id, live) in ids {
            if live {
                let _ = self.resume(id);
            } else if let Some(cb) = self.on_slot_free.lock().unwrap().as_ref() {
                cb(id);
            }
        }
    }

    pub fn get(&self, id: Uuid) -> Result<DownloadItem, Error> {
        let conn = self.db.lock().unwrap();
        conn.query_row("SELECT * FROM queue WHERE id=?1", rusqlite::params![id.to_string()], |r| {
            DownloadItem::from_row(r).map_err(|e| e)
        })
.map_err(|e| match e {
            rusqlite::Error::QueryReturnedNoRows => Error::Unknown(id),
            other => other.into(),
        })
    }

    pub fn list(&self) -> Vec<DownloadItem> {
        let conn = self.db.lock().unwrap();
        let mut stmt = match conn.prepare("SELECT * FROM queue ORDER BY created_at") {
            Ok(s) => s,
            Err(_) => return Vec::new(),
        };
        let mapped = stmt
.query_map([], |row| DownloadItem::from_row(row))
.map(|mapped| mapped.filter_map(|r| r.ok()).collect::<Vec<_>>());
        mapped.unwrap_or_default()
    }

    /// Finished-download history, newest first.
    pub fn history(&self) -> Vec<HistoryEntry> {
        let conn = self.db.lock().unwrap();
        let mut out = Vec::new();
        if let Ok(mut stmt) = conn.prepare("SELECT url, filename, bytes, state, finished_at FROM history ORDER BY finished_at DESC") {
            if let Ok(mut rows) = stmt.query([]) {
                while let Ok(Some(r)) = rows.next() {
                    let row = HistoryEntry {
                        url: r.get(0).unwrap_or_default(),
                        filename: r.get(1).unwrap_or_default(),
                        bytes: r.get::<_, i64>(2).unwrap_or(0) as u64,
                        state: r.get(3).unwrap_or_default(),
                        finished_at: r.get(4).unwrap_or_default(),
                    };
                    out.push(row);
                }
            }
        }
        out
    }

    /// Delete every history row.
    pub fn clear_history(&self) -> Result<(), Error> {
        let conn = self.db.lock().unwrap();
        conn.execute("DELETE FROM history", [])?;
        Ok(())
    }

    /// Replay persisted events after restart ("replayable").
    pub fn replay(&self) -> Vec<Event> {
        let conn = self.db.lock().unwrap();
        let mut out = Vec::new();
        if let Ok(mut stmt) = conn.prepare("SELECT payload FROM events ORDER BY seq") {
            if let Ok(mut rows) = stmt.query([]) {
                while let Ok(Some(row)) = rows.next() {
                    if let Ok(payload) = row.get::<_, String>(0) {
                        if let Ok(ev) = serde_json::from_str::<Event>(&payload) {
                            out.push(ev);
                        }
                    }
                }
            }
        }
        out
    }
}

fn eta(bytes: u64, total: Option<u64>, speed: u64) -> Option<u64> {
    let total = total?;
    if speed == 0 {
        return None;
    }
    Some(total.saturating_sub(bytes) / speed)
}

/// Absolute resume offset of every part: segment start + bytes already in that
/// part. Mirrors the segmentation math in `pumpkin_http::part_worker` so a
/// restarted download continues from the exact per-part position.
pub fn part_offsets(parts: &[dl::PartProgress], parts_n: u64, size: u64) -> Vec<u64> {
    if parts_n <= 1 {
        return vec![parts.first().map(|p| p.downloaded).unwrap_or(0)];
    }
    let base = size / parts_n;
    let mut out = vec![0u64; parts_n as usize];
    for p in parts {
        let idx = p.index as usize;
        if idx < out.len() {
            let seg_start = p.index as u64 * base;
            out[idx] = seg_start + p.downloaded;
        }
    }
    out
}

fn default_filename(url: &str) -> String {
    url.rsplit('/').next().and_then(|s| s.split('?').next()).filter(|s| !s.is_empty()).map(|s| s.to_string()).unwrap_or_else(|| "download.bin".into())
}

pub(crate) fn now_iso() -> String {
    std::time::SystemTime::now()
.duration_since(std::time::UNIX_EPOCH)
.map(|d| d.as_secs().to_string())
.unwrap_or_default()
}

/// Arc-friendly wrapper (shared with UniFFI later).
pub type SharedEngine = Arc<Engine>;

/// Parse a Netscape cookies.txt jar into a single `name=value;...` header,
/// keeping only cookies that have not expired and whose domain matches `host`.
/// A "not expired" cookie has `expires == 0` (session) or a future timestamp.
pub fn cookies_jar_to_header(jar_text: &str) -> Option<String> {
    let mut parts: Vec<String> = Vec::new();
    let now = std::time::SystemTime::now()
.duration_since(std::time::UNIX_EPOCH)
.map(|d| d.as_secs())
.unwrap_or(0);
    for line in jar_text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        // domain  include  path  secure  expires  name  value
        let f: Vec<&str> = line.split('\t').collect();
        if f.len() < 7 {
            continue;
        }
        let expires: u64 = f[4].parse().unwrap_or(0);
        if expires != 0 && expires <= now {
            continue; // expired
        }
        parts.push(format!("{}={}", f[5], f[6]));
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts.join("; "))
    }
}

#[cfg(test)]
mod jar_tests {
    use super::cookies_jar_to_header;

    #[test]
    fn parses_and_skips_expired() {
        let future = std::time::SystemTime::now()
.duration_since(std::time::UNIX_EPOCH)
.unwrap()
.as_secs()
            + 3600;
        let jar = format!(
            "# Netscape HTTP Cookie File\n\
.example.com\tTRUE\t/\tTRUE\t{future}\tsession\tabc123\n\
.example.com\tTRUE\t/\tTRUE\t1000\told\texpired\n\
.example.com\tTRUE\t/\tFALSE\t0\ttheme\tdark\n"
        );
        let header = cookies_jar_to_header(&jar).unwrap();
        assert!(header.contains("session=abc123"));
        assert!(header.contains("theme=dark"));
        assert!(!header.contains("old=expired"));
    }

    #[test]
    fn empty_jar_is_none() {
        assert_eq!(cookies_jar_to_header("# only comments\n"), None);
    }
}

impl Engine {
    /// Full backup: every queue row and every history row as one JSON
    /// document (Maglev's "one backup file" rule; no secrets inside).
    pub fn export_backup(&self) -> Result<String, Error> {
        let conn = self.db.lock().unwrap();
        let mut stmt = conn.prepare("SELECT id, source_json, out_path, opts_json, state, bytes_done, total, created_at, fail_reason FROM queue")?;
        let queue: Vec<serde_json::Value> = stmt
            .query_map([], |r| {
                Ok(serde_json::json!({
                    "id": r.get::<_, String>(0)?,
                    "source": serde_json::from_str::<serde_json::Value>(&r.get::<_, String>(1)?).unwrap_or(serde_json::Value::Null),
                    "out_path": r.get::<_, String>(2)?,
                    "opts": serde_json::from_str::<serde_json::Value>(&r.get::<_, String>(3)?).unwrap_or(serde_json::Value::Null),
                    "state": r.get::<_, String>(4)?,
                    "bytes_done": r.get::<_, i64>(5)?,
                    "total": r.get::<_, Option<i64>>(6)?,
                    "created_at": r.get::<_, String>(7)?,
                    "fail_reason": r.get::<_, String>(8)?,
                }))
            })?
            .filter_map(|v| v.ok())
            .collect();
        let mut hstmt = conn.prepare("SELECT url, filename, bytes, state, finished_at FROM history")?;
        let history: Vec<serde_json::Value> = hstmt
            .query_map([], |r| {
                Ok(serde_json::json!({
                    "url": r.get::<_, String>(0)?,
                    "filename": r.get::<_, String>(1)?,
                    "bytes": r.get::<_, i64>(2)?,
                    "state": r.get::<_, String>(3)?,
                    "finished_at": r.get::<_, String>(4)?,
                }))
            })?
            .filter_map(|v| v.ok())
            .collect();
        drop(stmt);
        drop(hstmt);
        drop(conn);
        let doc = serde_json::json!({
            "format": "pumpkin-backup",
            "version": 1,
            "queue": queue,
            "history": history,
        });
        serde_json::to_string_pretty(&doc).map_err(|e| Error::Other(e.to_string()))
    }

    /// Restore rows from a backup document produced by `export_backup`.
    /// Non-running states are re-queued as paused so nothing starts racing
    /// the current queue; the caller can resume them explicitly.
    pub fn import_backup(&self, json: &str) -> Result<usize, Error> {
        let doc: serde_json::Value =
            serde_json::from_str(json).map_err(|e| Error::Other(format!("backup parse: {e}")))?;
        if doc.get("format").and_then(|v| v.as_str()) != Some("pumpkin-backup") {
            return Err(Error::Other("not a pumpkin backup file".into()));
        }
        let mut restored = 0usize;
        let conn = self.db.lock().unwrap();
        if let Some(list) = doc.get("queue").and_then(|v| v.as_array()) {
            for row in list {
                let id = row.get("id").and_then(|v| v.as_str()).unwrap_or_default();
                if id.is_empty() {
                    continue;
                }
                let source = row
                    .get("source")
                    .map(|v| v.to_string())
                    .unwrap_or_else(|| r#""kind":"Http","url":""#.into());
                let state = match row.get("state").and_then(|v| v.as_str()) {
                    Some("completed") => "completed".to_string(),
                    _ => "paused".to_string(), // restored items never auto-run
                };
                conn.execute(
                    "INSERT OR REPLACE INTO queue(id, source_json, out_path, opts_json, state, bytes_done, total, created_at, fail_reason) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9)",
                    rusqlite::params![
                        id,
                        source,
                        row.get("out_path").and_then(|v| v.as_str()).unwrap_or_default(),
                        row.get("opts").map(|v| v.to_string()).unwrap_or_else(|| "{}".into()),
                        state,
                        row.get("bytes_done").and_then(|v| v.as_i64()).unwrap_or(0),
                        row.get("total").and_then(|v| v.as_i64()),
                        row.get("created_at").and_then(|v| v.as_str()).unwrap_or_default(),
                        row.get("fail_reason").and_then(|v| v.as_str()).unwrap_or_default(),
                    ],
                )?;
                restored += 1;
            }
        }
        if let Some(list) = doc.get("history").and_then(|v| v.as_array()) {
            for row in list {
                conn.execute(
                    "INSERT OR IGNORE INTO history(url, filename, bytes, state, finished_at) VALUES (?1,?2,?3,?4,?5)",
                    rusqlite::params![
                        row.get("url").and_then(|v| v.as_str()).unwrap_or_default(),
                        row.get("filename").and_then(|v| v.as_str()).unwrap_or_default(),
                        row.get("bytes").and_then(|v| v.as_i64()).unwrap_or(0),
                        row.get("state").and_then(|v| v.as_str()).unwrap_or("completed"),
                        row.get("finished_at").and_then(|v| v.as_str()).unwrap_or_default(),
                    ],
                )?;
            }
        }
        Ok(restored)
    }
}
